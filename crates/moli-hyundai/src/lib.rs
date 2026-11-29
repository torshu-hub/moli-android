//! Hyundai cars in Europe (Bluelink), through Hyundai's cloud, as Home
//! Assistant's `kia_uvo` reads and drives them (`hyundai_kia_connect_api`
//! 5.4.4): one device per car of the account.
//!
//! - **Connection** ([`auth`]): the account's e-mail and password, as in the
//!   app; the session is kept in the vault. The PIN, in the vault too, opens
//!   the orders that ask for it, never asked again.
//! - **Readings**: Hyundai's cached state of the car every 30 minutes (it
//!   does not wake the car). The car is woken (its 12 V battery pays for it)
//!   once a day at most when its last report is older than a day, outside
//!   22:00–07:00 (Home Assistant's defaults), and when asked (`refresh`).
//!   Each value keeps the age of the car's report. Too many calls: quiet
//!   for 2 hours.
//! - **Orders**: lock, climate (with its settings), charging and its limits,
//!   wake; on the newer protocol (« CCS2 ») also hazard lights, windows,
//!   charge port, valet mode, V2L limit. An order is *sent* when Hyundai
//!   takes it; its outcome comes from Hyundai's record of it, then the car's
//!   state is read again.
//! - **Position**: only with `gps = true`.

mod api;
mod auth;
mod model;
mod net;

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use moli_core::{Access, Device, DeviceId, InstanceId, Kind, PointSpec, Semantic, Unit, Value};
use moli_runtime::{BoxFuture, CommandRequest, Driver, DriverCtx};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior};

use api::{ApiError, Call, Client, Refusal};
use auth::LoginError;
use model::{Car, Position};

/// Hyundai's cached state, read this often (Home Assistant's default).
const POLL: Duration = Duration::from_secs(30 * 60);
/// The vehicle list is read again every this many polls (6 hours).
const LIST_EVERY: u32 = 12;
/// A car whose last report is older than this is woken (once, then not
/// again before as long), outside the quiet hours.
const WAKE_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
const QUIET_FROM: i8 = 22;
const QUIET_UNTIL: i8 = 7;
/// A newer car takes the wake and reports a little later.
const WAKE_READ_DELAY: Duration = Duration::from_secs(25);
const WAKE_LIMIT: Duration = Duration::from_secs(120);
/// After « too many calls ».
const QUIET_AFTER_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// A login that failed for another reason than the account is tried again.
const LOGIN_RETRY: Duration = Duration::from_secs(15 * 60);
/// An order's record is read this often, this many times.
const RECORD_EVERY: Duration = Duration::from_secs(10);
const RECORD_TRIES: u8 = 9;
const SETTINGS_KEY: &str = "climate";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Read the cars' position (one switch, at configuration).
    #[serde(default)]
    pub gps: bool,
}

#[derive(Debug)]
pub struct Hyundai {
    config: Config,
}

impl Hyundai {
    #[must_use]
    pub fn new(config: Config) -> Self {
        Self { config }
    }
}

impl Driver for Hyundai {
    fn kind(&self) -> &'static str {
        "hyundai"
    }

    fn run<'a>(&'a self, ctx: &'a mut DriverCtx) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(run(&self.config, ctx))
    }
}

// ---------------------------------------------------------------- points

fn label(key: &str) -> String {
    moli_i18n::tr(&format!("pilotes.hyundai.{key}"))
}

fn spec(
    key: &str,
    kind: Kind,
    unit: Option<Unit>,
    semantic: Semantic,
    read: bool,
    write: bool,
) -> PointSpec {
    PointSpec {
        key: key.into(),
        label: label(key).into(),
        kind,
        access: Access { read, write },
        unit,
        semantic,
    }
}

fn numeric(min: f64, max: f64, step: f64) -> Kind {
    Kind::Numeric {
        min: Some(min),
        max: Some(max),
        step: Some(step),
    }
}

fn plain() -> Kind {
    Kind::Numeric {
        min: None,
        max: None,
        step: None,
    }
}

fn choice(values: &[&str]) -> Kind {
    Kind::Enum {
        values: values.iter().map(|v| (*v).into()).collect(),
    }
}

fn unit(symbol: &str) -> Option<Unit> {
    Unit::parse(symbol).or_else(|| Some(Unit::Other(symbol.into())))
}

/// A reading's point (read-only, or the state of an order: see `car_points`).
fn reading(key: &str) -> PointSpec {
    let o = Semantic::Other;
    let km = || unit("km");
    match key {
        "battery" => spec(
            key,
            numeric(0.0, 100.0, 1.0),
            Some(Unit::Percent),
            Semantic::Battery,
            true,
            false,
        ),
        "battery_12v" | "battery_health" | "fuel_level" => spec(
            key,
            numeric(0.0, 100.0, 1.0),
            Some(Unit::Percent),
            o,
            true,
            false,
        ),
        "range" | "range_ev" | "range_fuel" | "odometer" => {
            spec(key, plain(), km(), o, true, false)
        }
        "charge_power" => spec(key, plain(), Some(Unit::Watt), Semantic::Power, true, false),
        "charge_remaining" => spec(key, plain(), Some(Unit::Minute), o, true, false),
        "charge_limit_ac" | "charge_limit_dc" => spec(
            key,
            numeric(50.0, 100.0, 10.0),
            Some(Unit::Percent),
            o,
            true,
            false,
        ),
        "v2l_limit" => spec(
            key,
            numeric(20.0, 80.0, 10.0),
            Some(Unit::Percent),
            o,
            true,
            false,
        ),
        "charging_current" => spec(key, choice(&["100", "90", "60"]), None, o, true, false),
        "tyre_front_left" | "tyre_front_right" | "tyre_rear_left" | "tyre_rear_right" => {
            spec(key, plain(), unit("bar"), o, true, false)
        }
        "outside_temperature" => spec(key, plain(), Some(Unit::Celsius), o, true, false),
        "driving_summary" | "driving_months" | "driving_days" | "trips_month" | "trips_today" => {
            spec(key, Kind::Text, None, o, true, false)
        }
        "seat_front_left" | "seat_front_right" | "seat_rear_left" | "seat_rear_right" => {
            let mut values = vec!["on"];
            values.extend(model::SEAT_STATES);
            spec(key, choice(&values), None, o, true, false)
        }
        "locked" => spec(key, Kind::Binary, None, Semantic::Lock, true, false),
        _ => spec(key, Kind::Binary, None, o, true, false),
    }
}

/// What the car's driving history gives (electric cars), read every 6 hours.
const DRIVING_POINTS: [&str; 6] = [
    "driving_summary",
    "driving_months",
    "driving_days",
    "trips_month",
    "trips_today",
    "trips_day",
];

/// The settings of the next climate start, kept by Moli (`private_state`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Settings {
    temperature: f64,
    minutes: i64,
    defrost: bool,
    heating: bool,
    steering_wheel: String,
    seats: [String; 4],
}

impl Default for Settings {
    /// Home Assistant's defaults: 21 °C for 5 minutes, nothing else.
    fn default() -> Self {
        Self {
            temperature: 21.0,
            minutes: 5,
            defrost: false,
            heating: false,
            steering_wheel: "off".into(),
            seats: std::array::from_fn(|_| "off".into()),
        }
    }
}

const SEAT_SETTINGS: [&str; 4] = [
    "climate_seat_front_left",
    "climate_seat_front_right",
    "climate_seat_rear_left",
    "climate_seat_rear_right",
];

impl Settings {
    /// « Clim au maximum »: the warmest the car takes (Home Assistant's
    /// highest, 30 °C), windscreen, rear window, mirrors and wheel heated;
    /// the duration and the seats as set.
    fn at_max(&self) -> Self {
        Self {
            temperature: 30.0,
            defrost: true,
            heating: true,
            steering_wheel: "high".into(),
            ..self.clone()
        }
    }

    fn values(&self) -> Vec<(&'static str, Value)> {
        let mut out = vec![
            ("climate_temperature", Value::Float(self.temperature)),
            ("climate_minutes", Value::Int(self.minutes)),
            ("climate_defrost", Value::Bool(self.defrost)),
            ("climate_heating", Value::Bool(self.heating)),
            (
                "climate_steering_wheel",
                Value::Text(self.steering_wheel.as_str().into()),
            ),
        ];
        for (key, seat) in SEAT_SETTINGS.iter().zip(&self.seats) {
            out.push((key, Value::Text(seat.as_str().into())));
        }
        out
    }

    /// Takes a setting; `false` when `key` is none.
    fn set(&mut self, key: &str, value: &Value) -> bool {
        let text = || as_text(value);
        match (key, value) {
            ("climate_temperature", Value::Float(t)) => self.temperature = (t * 2.0).round() / 2.0,
            ("climate_temperature", Value::Int(t)) => {
                self.temperature = f64::from(i32::try_from(*t).unwrap_or(21));
            }
            ("climate_minutes", Value::Int(m)) => self.minutes = *m,
            ("climate_minutes", Value::Float(m)) => self.minutes = model::whole(*m),
            ("climate_defrost", Value::Bool(b)) => self.defrost = *b,
            ("climate_heating", Value::Bool(b)) => self.heating = *b,
            ("climate_steering_wheel", _) => self.steering_wheel = text(),
            _ => match SEAT_SETTINGS.iter().position(|k| *k == key) {
                Some(i) => self.seats[i] = text(),
                None => return false,
            },
        }
        true
    }
}

fn setting_points() -> Vec<PointSpec> {
    let c = Semantic::Config;
    let mut out = vec![
        spec(
            "climate_temperature",
            numeric(14.0, 30.0, 0.5),
            Some(Unit::Celsius),
            c,
            true,
            true,
        ),
        spec(
            "climate_minutes",
            numeric(1.0, 30.0, 1.0),
            Some(Unit::Minute),
            c,
            true,
            true,
        ),
        spec("climate_defrost", Kind::Binary, None, c, true, true),
        spec("climate_heating", Kind::Binary, None, c, true, true),
        spec(
            "climate_steering_wheel",
            choice(&["off", "low", "high"]),
            None,
            c,
            true,
            true,
        ),
    ];
    for key in SEAT_SETTINGS {
        out.push(spec(key, choice(&model::SEAT_STATES), None, c, true, true));
    }
    out
}

/// The points of a car: the readings it gave at least once, its orders as
/// its engine and protocol allow, the climate settings, the position.
#[allow(clippy::too_many_lines)]
fn car_points(car: &Car, gps: bool, known: &BTreeSet<&'static str>) -> Vec<PointSpec> {
    let mut points: Vec<PointSpec> = Vec::new();
    let mut put = |p: PointSpec| {
        if !points.iter().any(|q| q.key == p.key) {
            points.push(p);
        }
    };
    let writable = |mut p: PointSpec| {
        p.access.write = true;
        p
    };
    let write_only =
        |key: &str, values: &[&str]| spec(key, choice(values), None, Semantic::Other, false, true);
    let plugs = car.engine.plugs_in();

    put(writable(reading("locked")));
    put(writable(reading("climate")));
    put(write_only("climate_max", &["start"]));
    if plugs {
        put(writable(reading("charging")));
        put(writable(reading("charge_limit_ac")));
        put(writable(reading("charge_limit_dc")));
        // Offered by Hyundai's app on the older cars too (an IONIQ 5 of
        // 2022): tried, Hyundai's refusal is said if the car does not take it.
        put(writable(reading("charging_current")));
        put(writable(reading("charge_port_open")));
        put(spec(
            "schedule",
            Kind::Text,
            None,
            Semantic::Other,
            true,
            true,
        ));
        for key in DRIVING_POINTS {
            if known.contains(key) {
                put(reading(key));
            }
        }
        // The trips of a day, on demand: write its date, read them back.
        if known.contains("trips_month") {
            put(spec(
                "trips_day",
                Kind::Text,
                None,
                Semantic::Other,
                true,
                true,
            ));
        }
        if car.recent() && known.contains("v2l_limit") {
            put(writable(reading("v2l_limit")));
        }
    }
    put(write_only("refresh", &["wake"]));
    put(spec(
        "last_order",
        Kind::Text,
        None,
        Semantic::Other,
        true,
        false,
    ));
    put(write_only("hazard", &["lights", "lights_horn"]));
    put(write_only("valet", &["on", "off"]));
    if car.recent() {
        put(write_only("windows", &["open", "close", "vent"]));
    }
    for key in known {
        put(reading(key));
    }
    for p in setting_points() {
        put(p);
    }
    put(spec(
        "alert",
        Kind::Binary,
        None,
        Semantic::Alert,
        true,
        false,
    ));
    put(spec(
        "detail",
        Kind::Text,
        None,
        Semantic::Other,
        true,
        false,
    ));
    put(spec(
        "updated",
        Kind::Text,
        None,
        Semantic::Other,
        true,
        false,
    ));
    if gps {
        put(spec(
            "latitude",
            plain(),
            None,
            Semantic::Other,
            true,
            false,
        ));
        put(spec(
            "longitude",
            plain(),
            None,
            Semantic::Other,
            true,
            false,
        ));
        put(spec(
            "location_updated",
            Kind::Text,
            None,
            Semantic::Other,
            true,
            false,
        ));
    }
    points
}

fn native(car: &Car) -> String {
    let id: String = car
        .id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    format!("car_{id}")
}

fn device(instance: &InstanceId, car: &Car, points: Vec<PointSpec>) -> Device {
    Device {
        id: DeviceId::new(instance, &native(car)),
        instance: instance.clone(),
        native_name: car.name.as_str().into(),
        manufacturer: Some("Hyundai".into()),
        model: (!car.model.is_empty()).then(|| car.model.as_str().into()),
        description: Some(moli_i18n::tr!("pilotes.hyundai.voiture").into()),
        native_room: None,
        members: Vec::new(),
        points,
    }
}

/// A time as the house reads it (`2026-11-28 14:05`).
fn shown(at: jiff::Timestamp) -> String {
    at.to_zoned(jiff::tz::TimeZone::system())
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

fn millis(at: jiff::Timestamp) -> u64 {
    u64::try_from(at.as_millisecond()).unwrap_or(0)
}

// ---------------------------------------------------------------- orders

/// What an order asks of the car.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Order {
    /// A climate setting: kept by Moli, nothing sent.
    Setting(String, Value),
    Lock(bool),
    Climate(bool),
    Charge(bool),
    Limits {
        ac: i64,
        dc: i64,
    },
    Current(i64),
    Port(bool),
    V2l(i64),
    Wake,
    /// The climate at full heat in one touch.
    ClimateMax,
    /// The trips of one day (`YYYYMMDD`), read now.
    TripsDay(String),
    /// The departures and off-peak charging, as the car page sends them.
    Schedule(model::Schedule),
    Hazard {
        horn: bool,
    },
    Windows(i64),
    Valet(bool),
}

fn as_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Int(n) => Some(*n != 0),
        _ => None,
    }
}

fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Int(n) => Some(*n),
        Value::Float(f) => Some(model::whole(*f)),
        Value::Text(t) => t.parse().ok(),
        _ => None,
    }
}

fn as_text(value: &Value) -> String {
    match value {
        Value::Text(t) => t.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
    }
}

/// The order a write is (`current` reads the car's other values).
pub(crate) fn plan(
    key: &str,
    value: &Value,
    current: impl Fn(&str) -> Option<Value>,
) -> Result<Order, String> {
    let bad = || moli_i18n::tr!("pilotes.hyundai.valeur_refusee", key = key);
    Ok(match key {
        "climate_max" => Order::ClimateMax,
        "trips_day" => Order::TripsDay(day_of(&as_text(value)).ok_or_else(bad)?),
        k if k.starts_with("climate_") => Order::Setting(k.to_owned(), value.clone()),
        "locked" => Order::Lock(as_bool(value).ok_or_else(bad)?),
        "climate" => Order::Climate(as_bool(value).ok_or_else(bad)?),
        "charging" => Order::Charge(as_bool(value).ok_or_else(bad)?),
        "charge_limit_ac" | "charge_limit_dc" => {
            let n = as_int(value).ok_or_else(bad)?;
            let other = if key == "charge_limit_ac" {
                "charge_limit_dc"
            } else {
                "charge_limit_ac"
            };
            let other = current(other).as_ref().and_then(as_int).unwrap_or(n);
            if key == "charge_limit_ac" {
                Order::Limits { ac: n, dc: other }
            } else {
                Order::Limits { ac: other, dc: n }
            }
        }
        "charging_current" => Order::Current(match as_text(value).as_str() {
            "100" => 1,
            "90" => 2,
            "60" => 3,
            _ => return Err(bad()),
        }),
        "charge_port_open" => Order::Port(as_bool(value).ok_or_else(bad)?),
        "v2l_limit" => Order::V2l(as_int(value).ok_or_else(bad)?),
        "refresh" => Order::Wake,
        "schedule" => Order::Schedule(
            model::Schedule::parse(&as_text(value))
                .map_err(|why| moli_i18n::tr!("pilotes.hyundai.programme_illisible", why = why))?,
        ),
        "hazard" => Order::Hazard {
            horn: as_text(value) == "lights_horn",
        },
        "windows" => Order::Windows(match as_text(value).as_str() {
            "close" => 0,
            "open" => 1,
            "vent" => 2,
            _ => return Err(bad()),
        }),
        "valet" => Order::Valet(as_text(value) == "on"),
        _ => return Err(bad()),
    })
}

/// A day asked by the car page (`YYYY-MM-DD`), as Hyundai takes it (`YYYYMMDD`).
fn day_of(text: &str) -> Option<String> {
    let digits: String = text.trim().chars().filter(char::is_ascii_digit).collect();
    let ok = digits.len() == 8
        && jiff::civil::Date::new(
            digits[..4].parse().ok()?,
            digits[4..6].parse().ok()?,
            digits[6..].parse().ok()?,
        )
        .is_ok();
    ok.then_some(digits)
}

fn seat_codes(settings: &Settings) -> [i64; 4] {
    std::array::from_fn(|i| model::seat_code(&settings.seats[i]))
}

fn wheel_level(settings: &Settings) -> i64 {
    match settings.steering_wheel.as_str() {
        "low" => 1,
        "high" => 2,
        _ => 0,
    }
}

/// The call an order makes, as the library sends it for this car.
#[allow(clippy::too_many_lines)]
pub(crate) fn call_of(
    order: &Order,
    car: &Car,
    settings: &Settings,
    device_id: &str,
) -> Option<Call> {
    let v1 = |rest: &str| format!("/api/v1/spa/vehicles/{}/{rest}", car.id);
    let v2 = |rest: &str| format!("/api/v2/spa/vehicles/{}/{rest}", car.id);
    let ccs2 = car.ccs2;
    let recent = car.recent();
    let word = |on: bool, yes: &str, no: &str| if on { yes.to_owned() } else { no.to_owned() };
    Some(match order {
        Order::Setting(..) | Order::Wake | Order::TripsDay(_) => return None,
        Order::ClimateMax => {
            return call_of(&Order::Climate(true), car, &settings.at_max(), device_id);
        }
        Order::Schedule(schedule) => Call::post(
            v2("ccs2/reservation/chargehvac"),
            schedule.payload(),
            ccs2,
            true,
        ),
        Order::Lock(lock) => {
            let action = word(*lock, "close", "open");
            if recent {
                Call::post(
                    v2("ccs2/control/door"),
                    json!({"command": action}),
                    ccs2,
                    true,
                )
            } else {
                Call::post(
                    v1("control/door"),
                    json!({"action": action, "deviceId": device_id}),
                    ccs2,
                    false,
                )
            }
        }
        Order::Charge(on) => {
            let action = word(*on, "start", "stop");
            if recent {
                Call::post(
                    v2("ccs2/control/charge"),
                    json!({"command": action}),
                    ccs2,
                    true,
                )
            } else {
                Call::post(
                    v1("control/charge"),
                    json!({"action": action, "deviceId": device_id}),
                    ccs2,
                    false,
                )
            }
        }
        Order::Climate(false) => {
            if recent {
                Call::post(
                    v2("ccs2/control/temperature"),
                    json!({"command": "stop"}),
                    ccs2,
                    true,
                )
            } else {
                Call::post(
                    v1("control/temperature"),
                    json!({"action": "stop", "hvacType": 0, "options": {"defrost": true, "heating1": 1}, "tempCode": "10H", "unit": "C"}),
                    ccs2,
                    false,
                )
            }
        }
        Order::Climate(true) => {
            let seats = seat_codes(settings);
            if recent {
                Call::post(
                    v2("ccs2/control/temperature"),
                    json!({
                        "command": "start",
                        "ignitionDuration": settings.minutes,
                        "strgWhlHeating": wheel_level(settings),
                        "hvacTempType": 1,
                        "hvacTemp": settings.temperature,
                        "sideRearMirrorHeating": i64::from(settings.heating),
                        "drvSeatLoc": "L",
                        "seatClimateInfo": {
                            "drvSeatClimateState": seats[0],
                            "psgSeatClimateState": seats[1],
                            "rlSeatClimateState": seats[2],
                            "rrSeatClimateState": seats[3],
                        },
                        "tempUnit": "C",
                        "windshieldFrontDefogState": settings.defrost,
                    }),
                    ccs2,
                    true,
                )
            } else {
                // The older cars take the temperature as an index (14 °C
                // = 0, by half degrees) in hexadecimal, `0EH` style.
                let index = model::whole((settings.temperature.clamp(14.0, 31.5) - 14.0) * 2.0);
                let mut options = json!({
                    "defrost": settings.defrost,
                    "heating1": i64::from(settings.heating),
                    "igniOnDuration": settings.minutes,
                });
                if wheel_level(settings) > 0 {
                    options["wheelHeating"] = json!(wheel_level(settings));
                }
                if seats.iter().any(|s| *s != 0) {
                    options["seatHeaterVentCMD"] = json!({
                        "drvSeatOptCmd": seats[0],
                        "astSeatOptCmd": seats[1],
                        "rlSeatOptCmd": seats[2],
                        "rrSeatOptCmd": seats[3],
                    });
                }
                Call::post(
                    v1("control/temperature"),
                    json!({"action": "start", "hvacType": 0, "options": options, "tempCode": format!("{index:02X}H"), "unit": "C"}),
                    ccs2,
                    false,
                )
            }
        }
        Order::Limits { ac, dc } => Call::post(
            v1("charge/target"),
            json!({"targetSOClist": [{"plugType": 0, "targetSOClevel": dc}, {"plugType": 1, "targetSOClevel": ac}]}),
            ccs2,
            false,
        ),
        Order::Current(level) => Call::post(
            v1("ccs2/charge/chargingcurrent"),
            json!({"chargingCurrent": level}),
            ccs2,
            false,
        ),
        Order::V2l(limit) => Call::post(
            v1("ccs2/charge/dischargelimit"),
            json!({"dischargingLimit": limit}),
            ccs2,
            false,
        ),
        Order::Port(open) => Call::post(
            v2("control/portdoor"),
            json!({"action": word(*open, "open", "close")}),
            ccs2,
            true,
        ),
        Order::Hazard { horn } => Call::post(
            v2(if *horn {
                "ccs2/control/hornlight"
            } else {
                "ccs2/control/light"
            }),
            json!({"command": "on"}),
            ccs2,
            true,
        ),
        Order::Windows(state) => Call::post(
            v2("control/windowcurtain"),
            json!({"backLeft": state, "backRight": state, "frontLeft": state, "frontRight": state}),
            ccs2,
            true,
        ),
        Order::Valet(on) => Call::post(
            v2("control/valet"),
            json!({"action": word(*on, "activate", "deactivate")}),
            ccs2,
            true,
        ),
    })
}

/// An order's refusal, in words.
fn refusal_words(err: &ApiError) -> String {
    match err.refusal() {
        Some(Refusal::Pin) => moli_i18n::tr!("pilotes.hyundai.pin_refuse"),
        Some(Refusal::Duplicate) => moli_i18n::tr!("pilotes.hyundai.ordre_en_cours"),
        Some(Refusal::Unsupported) => moli_i18n::tr!("pilotes.hyundai.non_pris_en_charge"),
        Some(Refusal::NotReached | Refusal::Unavailable) => {
            moli_i18n::tr!("pilotes.hyundai.voiture_injoignable")
        }
        Some(Refusal::TooMany) => moli_i18n::tr!("pilotes.hyundai.trop_d_appels"),
        _ => moli_i18n::tr!("pilotes.hyundai.echec", why = err.to_string()),
    }
}

// ---------------------------------------------------------------- the loop

/// What the driver knows of one car.
#[derive(Debug)]
struct Tracked {
    car: Car,
    id: DeviceId,
    known: BTreeSet<&'static str>,
    reported: Option<jiff::Timestamp>,
    last_wake: Option<Instant>,
    /// A wake asked by a person: when, for `last_order` once the car read.
    asked_wake: Option<i64>,
    /// A wake taken: read the state then.
    read_at: Option<Instant>,
}

/// An order Hyundai took, whose record is followed.
#[derive(Debug)]
struct Pending {
    car: usize,
    msg_id: Option<String>,
    next: Instant,
    tries: u8,
    /// The order (its point and value) and when it was asked, for `last_order`.
    key: String,
    value: Value,
    since: i64,
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Where the car's last order is (`last_order`, JSON): `sending` to
/// Hyundai, `sent` (the car carries it out), then `done`, `failed`,
/// `no_answer` or `refused` (by Hyundai, `message` says why). The car page
/// shows it under its buttons.
fn order_state(
    ctx: &DriverCtx,
    id: &DeviceId,
    (key, value): (&str, &Value),
    state: &str,
    since: i64,
    message: Option<&str>,
) {
    let value = match value {
        Value::Bool(b) => json!(b),
        Value::Int(n) => json!(n),
        Value::Float(f) => json!(f),
        Value::Text(t) => json!(t.as_ref()),
        Value::Null => Json::Null,
    };
    let text = json!({
        "key": key,
        "value": value,
        "state": state,
        "since": since,
        "at": now_ms(),
        "message": message,
    })
    .to_string();
    ctx.set_state(id, "last_order", Value::Text(text.into()));
}

/// A long call, made aside so the loop keeps answering.
#[derive(Debug)]
struct Woken {
    car: usize,
    result: Result<(), String>,
}

struct State<'a> {
    config: &'a Config,
    client: Client,
    cars: Vec<Tracked>,
    settings: HashMap<String, Settings>,
    pending: Vec<Pending>,
    quiet_until: Option<Instant>,
    woken: mpsc::Sender<Woken>,
}

impl State<'_> {
    fn quiet(&self) -> bool {
        self.quiet_until.is_some_and(|until| Instant::now() < until)
    }

    fn note(&mut self, ctx: &DriverCtx, what: &str, err: &ApiError) {
        if err.refusal() == Some(Refusal::TooMany) {
            tracing::warn!(instance = %ctx.instance(), "hyundai: too many calls, quiet for 2 hours");
            self.quiet_until = Some(Instant::now() + QUIET_AFTER_LIMIT);
            ctx.warn(moli_i18n::tr!("pilotes.hyundai.trop_d_appels"));
        } else {
            tracing::warn!(instance = %ctx.instance(), error = %err, "hyundai {what} failed");
        }
    }

    fn settings_of(&self, car: &Car) -> Settings {
        self.settings.get(&car.id).cloned().unwrap_or_default()
    }

    async fn keep_settings(&self, ctx: &DriverCtx) {
        if let Some(store) = ctx.private_state()
            && let Ok(text) = serde_json::to_string(&self.settings)
            && let Err(e) = store
                .set_if_changed(vec![(SETTINGS_KEY.into(), text.clone(), text)])
                .await
        {
            tracing::warn!(instance = %ctx.instance(), error = %e, "hyundai: climate settings not kept on disk");
        }
    }

    fn publish_device(&self, ctx: &DriverCtx, i: usize) {
        let t = &self.cars[i];
        ctx.upsert_device(device(
            ctx.instance(),
            &t.car,
            car_points(&t.car, self.config.gps, &t.known),
        ));
        for (key, value) in self.settings_of(&t.car).values() {
            ctx.set_state(&t.id, key, value);
        }
    }

    /// The account's cars, their devices published, gone ones removed.
    async fn sync_cars(&mut self, ctx: &DriverCtx) -> Result<(), ApiError> {
        let answer = self
            .client
            .call(ctx, &Call::get("/api/v1/spa/vehicles".into(), 0))
            .await?;
        let cars = model::cars(&answer);
        let mut tracked = Vec::new();
        for car in cars {
            let previous = self.cars.iter().position(|t| t.car.id == car.id);
            let t = match previous {
                Some(i) => {
                    let mut t = self.cars.remove(i);
                    t.car = car;
                    t
                }
                None => Tracked {
                    id: ctx.device_id(&native(&car)),
                    car,
                    known: BTreeSet::new(),
                    reported: None,
                    last_wake: None,
                    asked_wake: None,
                    read_at: None,
                },
            };
            tracked.push(t);
        }
        self.cars = tracked;
        let wanted: BTreeSet<DeviceId> = self.cars.iter().map(|t| t.id.clone()).collect();
        for gone in ctx
            .known_devices()
            .into_iter()
            .filter(|d| !wanted.contains(d))
        {
            ctx.remove_device(&gone);
        }
        for i in 0..self.cars.len() {
            self.publish_device(ctx, i);
        }
        Ok(())
    }

    /// Hyundai's cached state of one car (and its parked position).
    async fn read(&mut self, ctx: &DriverCtx, i: usize) -> Result<(), ApiError> {
        let car = self.cars[i].car.clone();
        let answer = self
            .client
            .call(
                ctx,
                &Call::get(
                    format!("/api/v1/spa/vehicles/{}/ccs2/carstatus/latest", car.id),
                    car.ccs2,
                ),
            )
            .await?;
        let state = &answer["resMsg"]["state"]["Vehicle"];
        let mut position = if self.config.gps {
            model::position(state)
        } else {
            None
        };
        if self.config.gps {
            // The parked position is newer than the one inside the state.
            match self
                .client
                .call(
                    ctx,
                    &Call::get(format!("/api/v1/spa/vehicles/{}/location/park", car.id), 0),
                )
                .await
            {
                Ok(park) => position = model::parked(&park, false).or(position),
                Err(e) => {
                    tracing::debug!(instance = %ctx.instance(), error = %e, "hyundai: no parked position");
                }
            }
        }
        self.publish_state(ctx, i, state, position);
        Ok(())
    }

    fn publish_state(
        &mut self,
        ctx: &DriverCtx,
        i: usize,
        state: &Json,
        position: Option<Position>,
    ) {
        let readings = model::readings(state, self.cars[i].car.engine);
        let reported = model::reported(state);
        let t = &mut self.cars[i];
        let before = t.known.len();
        for (key, value) in &readings {
            if *value != Value::Null {
                t.known.insert(key);
            }
        }
        let grew = t.known.len() != before;
        t.reported = reported.or(t.reported);
        if grew {
            self.publish_device(ctx, i);
        }
        let t = &self.cars[i];
        let put = |key: &str, value: Value| match reported {
            Some(at) => ctx.set_state_at(&t.id, key, value, millis(at)),
            None => ctx.set_state(&t.id, key, value),
        };
        let mut warnings = Vec::new();
        for (key, value) in readings {
            if !t.known.contains(key) {
                continue;
            }
            if model::WARNINGS.contains(&key) && value == Value::Bool(true) {
                warnings.push(label(key));
            }
            put(key, value);
        }
        put("alert", Value::Bool(!warnings.is_empty()));
        put("detail", Value::Text(warnings.join(", ").into()));
        if t.car.engine.plugs_in()
            && let Some(plan) = model::Schedule::from_state(state)
        {
            put("schedule", Value::Text(plan.text().into()));
        }
        if let Some(at) = reported {
            put("updated", Value::Text(shown(at).into()));
        }
        if let Some(p) = position {
            let put = |key: &str, value: Value| match p.at {
                Some(at) => ctx.set_state_at(&t.id, key, value, millis(at)),
                None => ctx.set_state(&t.id, key, value),
            };
            put("latitude", Value::Float(p.latitude));
            put("longitude", Value::Float(p.longitude));
            if let Some(at) = p.at {
                put("location_updated", Value::Text(shown(at).into()));
            }
        }
        ctx.set_availability(&t.id, true);
    }

    /// The driving history and the trips of an electric car (every 6
    /// hours: four calls). A car that has none keeps no such point.
    async fn read_driving(&mut self, ctx: &DriverCtx, i: usize) {
        let car = self.cars[i].car.clone();
        if !car.engine.plugs_in() {
            return;
        }
        let post = |rest: &str, body: Json| {
            Call::post(
                format!("/api/v1/spa/vehicles/{}/{rest}", car.id),
                body,
                car.ccs2,
                false,
            )
        };
        let today = jiff::Zoned::now();
        let yyyymm = today.strftime("%Y%m").to_string();
        let yyyymmdd = today.strftime("%Y%m%d").to_string();
        let mut values: Vec<(&'static str, Value)> = Vec::new();
        let all_time = self
            .client
            .call(ctx, &post("drvhistory", json!({"periodTarget": 1})))
            .await;
        let days = self
            .client
            .call(ctx, &post("drvhistory", json!({"periodTarget": 0})))
            .await;
        match (&all_time, &days) {
            (Ok(a), Ok(d)) => values.extend(model::driving(a, d)),
            (Err(e), _) | (_, Err(e)) => {
                tracing::info!(instance = %ctx.instance(), error = %e, "hyundai: no driving history");
            }
        }
        match self
            .client
            .call(
                ctx,
                &post(
                    "tripinfo",
                    json!({"tripPeriodType": 0, "setTripMonth": yyyymm}),
                ),
            )
            .await
        {
            Ok(a) => values.extend(model::trips_month(&a, &yyyymm).map(|v| ("trips_month", v))),
            Err(e) => {
                tracing::info!(instance = %ctx.instance(), error = %e, "hyundai: no trips of the month");
            }
        }
        match self
            .client
            .call(
                ctx,
                &post(
                    "tripinfo",
                    json!({"tripPeriodType": 1, "setTripDay": yyyymmdd}),
                ),
            )
            .await
        {
            Ok(a) => values.extend(
                model::trips_day(&a, &today.strftime("%Y-%m-%d").to_string())
                    .map(|v| ("trips_today", v)),
            ),
            Err(e) => {
                tracing::info!(instance = %ctx.instance(), error = %e, "hyundai: no trips of the day");
            }
        }
        let t = &mut self.cars[i];
        let before = t.known.len();
        for (key, _) in &values {
            t.known.insert(key);
        }
        if t.known.len() != before {
            self.publish_device(ctx, i);
        }
        let id = self.cars[i].id.clone();
        for (key, value) in values {
            ctx.set_state(&id, key, value);
        }
    }

    async fn read_all(&mut self, ctx: &DriverCtx) {
        for i in 0..self.cars.len() {
            if let Err(e) = self.read(ctx, i).await {
                self.note(ctx, "reading", &e);
                if self.quiet() {
                    return;
                }
            }
        }
    }

    /// Wakes a car, aside: the older cars answer only once they reported.
    async fn wake(&mut self, ctx: &DriverCtx, i: usize) -> Result<(), ApiError> {
        let car = self.cars[i].car.clone();
        let path = if car.recent() {
            format!("/api/v1/spa/vehicles/{}/ccs2/carstatus", car.id)
        } else {
            format!("/api/v1/spa/vehicles/{}/status", car.id)
        };
        // The token is made valid here; the long call itself goes aside.
        let token = self.client.token(ctx).await?;
        let request = self
            .client
            .prepared(&token, &Call::get(path, car.ccs2).within(WAKE_LIMIT));
        self.cars[i].last_wake = Some(Instant::now());
        let sender = self.woken.clone();
        tokio::spawn(async move {
            let result = request.send().await.map_err(|e| e.to_string());
            let _ = sender.send(Woken { car: i, result }).await;
        });
        Ok(())
    }

    /// Cars to wake: a report older than a day, none woken for a day, not
    /// in the quiet hours.
    async fn wake_old(&mut self, ctx: &DriverCtx) {
        let hour = jiff::Zoned::now().hour();
        if self.quiet() || !(QUIET_UNTIL..QUIET_FROM).contains(&hour) {
            return;
        }
        let now = jiff::Timestamp::now();
        for i in 0..self.cars.len() {
            let t = &self.cars[i];
            let old = t
                .reported
                .is_none_or(|at| now.duration_since(at).unsigned_abs() > WAKE_AFTER);
            let rested = t.last_wake.is_none_or(|w| w.elapsed() > WAKE_AFTER);
            if old && rested {
                tracing::info!(instance = %ctx.instance(), "hyundai: the car's last report is old, waking it");
                if let Err(e) = self.wake(ctx, i).await {
                    self.note(ctx, "wake", &e);
                }
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    async fn command(&mut self, ctx: &DriverCtx, cmd: CommandRequest) {
        let Some(i) = self.cars.iter().position(|t| t.id == cmd.device.id) else {
            cmd.reply(Err(moli_i18n::tr!("pilotes.hyundai.voiture_inconnue")));
            return;
        };
        let car = self.cars[i].car.clone();
        let id = self.cars[i].id.clone();
        let order = match plan(cmd.key.as_ref(), &cmd.value, |k| ctx.current(&id, k)) {
            Ok(order) => order,
            Err(why) => {
                cmd.reply(Err(why));
                return;
            }
        };
        match order {
            Order::Setting(key, value) => {
                let mut settings = self.settings_of(&car);
                if settings.set(&key, &value) {
                    self.settings.insert(car.id.clone(), settings);
                    ctx.set_state(&id, &key, value);
                    self.keep_settings(ctx).await;
                    cmd.reply(Ok(()));
                } else {
                    cmd.reply(Err(moli_i18n::tr!(
                        "pilotes.hyundai.valeur_refusee",
                        key = key
                    )));
                }
            }
            Order::TripsDay(day) => {
                let body = json!({"tripPeriodType": 1, "setTripDay": day});
                let call = Call::post(
                    format!("/api/v1/spa/vehicles/{}/tripinfo", car.id),
                    body,
                    car.ccs2,
                    false,
                );
                match self.client.call(ctx, &call).await {
                    Ok(answer) => {
                        let date = format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]);
                        if let Some(value) = model::trips_day(&answer, &date) {
                            ctx.set_state(&id, "trips_day", value);
                        }
                        cmd.reply(Ok(()));
                    }
                    Err(e) => {
                        cmd.reply(Err(refusal_words(&e)));
                        self.note(ctx, "trips of a day", &e);
                    }
                }
            }
            Order::Wake => {
                let since = now_ms();
                let (key, value) = (cmd.key.to_string(), cmd.value.clone());
                let asked = (key.as_str(), &value);
                order_state(ctx, &id, asked, "sending", since, None);
                match self.wake(ctx, i).await {
                    Ok(()) => {
                        order_state(ctx, &id, asked, "sent", since, None);
                        self.cars[i].asked_wake = Some(since);
                        cmd.reply(Ok(()));
                    }
                    Err(e) => {
                        let words = refusal_words(&e);
                        order_state(ctx, &id, asked, "refused", since, Some(&words));
                        cmd.reply(Err(words));
                        self.note(ctx, "wake", &e);
                    }
                }
            }
            order => {
                let settings = self.settings_of(&car);
                let device_id = self.client.device_id().to_owned();
                let Some(call) = call_of(&order, &car, &settings, &device_id) else {
                    let why = moli_i18n::tr!("pilotes.hyundai.valeur_refusee", key = cmd.key);
                    cmd.reply(Err(why));
                    return;
                };
                let since = now_ms();
                let (key, value) = (cmd.key.to_string(), cmd.value.clone());
                let asked = (key.as_str(), &value);
                order_state(ctx, &id, asked, "sending", since, None);
                match self.client.call(ctx, &call).await {
                    Ok(answer) => {
                        tracing::info!(instance = %ctx.instance(), order = ?order, "hyundai: order sent");
                        order_state(ctx, &id, asked, "sent", since, None);
                        cmd.reply(Ok(()));
                        ctx.clear_warning();
                        self.pending.push(Pending {
                            car: i,
                            msg_id: answer["msgId"].as_str().map(str::to_owned),
                            next: Instant::now() + RECORD_EVERY,
                            tries: 0,
                            key: key.clone(),
                            value: value.clone(),
                            since,
                        });
                    }
                    Err(e) => {
                        let words = refusal_words(&e);
                        tracing::warn!(instance = %ctx.instance(), order = ?order, error = %e, "hyundai: order refused");
                        order_state(ctx, &id, asked, "refused", since, Some(&words));
                        if e.refusal() == Some(Refusal::Pin) {
                            ctx.warn(words.clone());
                        }
                        cmd.reply(Err(words));
                    }
                }
            }
        }
    }

    /// Follows the orders sent: their record, then the car's state.
    async fn follow(&mut self, ctx: &DriverCtx) {
        let now = Instant::now();
        let due: Vec<Pending> = {
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
                .into_iter()
                .partition(|p| p.next <= now);
            self.pending = later;
            due
        };
        for mut p in due {
            let car = self.cars.get(p.car).map(|t| t.car.clone());
            let Some(car) = car else { continue };
            let outcome = match &p.msg_id {
                Some(msg) => match self
                    .client
                    .call(
                        ctx,
                        &Call::get(
                            format!("/api/v1/spa/notifications/{}/records", car.id),
                            car.ccs2,
                        ),
                    )
                    .await
                {
                    Ok(records) => record_result(&records, msg),
                    Err(e) => {
                        self.note(ctx, "order record", &e);
                        None
                    }
                },
                None => Some("success".to_owned()),
            };
            p.tries += 1;
            let id = self.cars[p.car].id.clone();
            let asked = (p.key.as_str(), &p.value);
            match outcome.as_deref() {
                None if p.tries < RECORD_TRIES => {
                    p.next = Instant::now() + RECORD_EVERY;
                    self.pending.push(p);
                    continue;
                }
                Some("success") => order_state(ctx, &id, asked, "done", p.since, None),
                Some("fail") => {
                    order_state(ctx, &id, asked, "failed", p.since, None);
                    ctx.warn(moli_i18n::tr!(
                        "pilotes.hyundai.ordre_echoue",
                        car = car.name
                    ));
                }
                Some("non-response") | None => {
                    order_state(ctx, &id, asked, "no_answer", p.since, None);
                    ctx.warn(moli_i18n::tr!(
                        "pilotes.hyundai.ordre_sans_reponse",
                        car = car.name
                    ));
                }
                Some(other) => {
                    tracing::info!(instance = %ctx.instance(), result = other, "hyundai: order record");
                    order_state(ctx, &id, asked, "done", p.since, None);
                }
            }
            if let Err(e) = self.read(ctx, p.car).await {
                self.note(ctx, "reading", &e);
            }
        }
    }

    fn next_due(&self) -> Option<Instant> {
        let pending = self.pending.iter().map(|p| p.next);
        let reads = self.cars.iter().filter_map(|t| t.read_at);
        pending.chain(reads).min()
    }
}

/// An order's outcome in Hyundai's records: `success`, `fail`,
/// `non-response`, or `None` while it is pending or not listed yet.
fn record_result(records: &Json, msg_id: &str) -> Option<String> {
    records["resMsg"]
        .as_array()?
        .iter()
        .find(|r| r["recordId"].as_str() == Some(msg_id))
        .and_then(|r| r["result"].as_str().map(str::to_owned))
}

async fn idle(ctx: &mut DriverCtx, for_how_long: Duration, why: &str) -> bool {
    let until = Instant::now() + for_how_long;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(until) => return true,
            cmd = ctx.next_command() => match cmd {
                Some(cmd) => cmd.reply(Err(why.to_owned())),
                None => return false,
            },
        }
    }
}

#[allow(clippy::too_many_lines)]
async fn run(config: &Config, ctx: &mut DriverCtx) -> anyhow::Result<()> {
    let Some(client) = Client::load(ctx) else {
        ctx.wait_for(moli_i18n::tr!(
            "pilotes.hyundai.identifiants_manquants",
            instance = ctx.instance(),
            missing = Client::missing(ctx)
        ));
        ctx.cancelled().await;
        return Ok(());
    };
    let settings: HashMap<String, Settings> = ctx
        .private_state()
        .and_then(|s| s.get(SETTINGS_KEY))
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let (woken, mut woken_rx) = mpsc::channel(8);
    let mut state = State {
        config,
        client,
        cars: Vec::new(),
        settings,
        pending: Vec::new(),
        quiet_until: None,
        woken,
    };

    // The cars of the account: the login happens here.
    loop {
        match state.sync_cars(ctx).await {
            Ok(()) => break,
            Err(ApiError::Login(LoginError::Credentials)) => {
                ctx.wait_for(moli_i18n::tr!(
                    "pilotes.hyundai.identifiants_refuses",
                    instance = ctx.instance()
                ));
                ctx.cancelled().await;
                return Ok(());
            }
            Err(ApiError::Login(LoginError::Consent)) => {
                ctx.wait_for(moli_i18n::tr!("pilotes.hyundai.conditions_a_accepter"));
                ctx.cancelled().await;
                return Ok(());
            }
            Err(e) => {
                tracing::warn!(instance = %ctx.instance(), error = %e, "hyundai: cannot reach the account, trying again in 15 minutes");
                let why = moli_i18n::tr!("pilotes.hyundai.compte_injoignable", why = e.to_string());
                ctx.warn(why.clone());
                if !idle(ctx, LOGIN_RETRY, &why).await {
                    return Ok(());
                }
            }
        }
    }
    ctx.clear_warning();
    if state.cars.is_empty() {
        ctx.warn(moli_i18n::tr!("pilotes.hyundai.aucune_voiture"));
    } else if !state.client.has_pin() {
        ctx.warn(moli_i18n::tr!("pilotes.hyundai.pin_manquant"));
    }
    state.read_all(ctx).await;
    for i in 0..state.cars.len() {
        state.read_driving(ctx, i).await;
    }
    state.wake_old(ctx).await;
    ctx.ready();

    let mut poll = tokio::time::interval(POLL);
    poll.set_missed_tick_behavior(MissedTickBehavior::Delay);
    poll.tick().await;
    let mut polls: u32 = 0;
    let far = || Instant::now() + Duration::from_secs(24 * 60 * 60);

    loop {
        let renew_at = state.client.token_ends().unwrap_or_else(far);
        let due_at = state.next_due().unwrap_or_else(far);
        tokio::select! {
            _ = poll.tick() => {
                polls += 1;
                if !state.quiet() {
                    // The account's cars change rarely: every 6 hours.
                    if polls.is_multiple_of(LIST_EVERY)
                        && let Err(e) = state.sync_cars(ctx).await
                    {
                        state.note(ctx, "vehicle list", &e);
                    }
                    state.read_all(ctx).await;
                    if polls.is_multiple_of(LIST_EVERY) {
                        for i in 0..state.cars.len() {
                            state.read_driving(ctx, i).await;
                        }
                    }
                    state.wake_old(ctx).await;
                }
            }
            () = tokio::time::sleep_until(renew_at) => {
                // Renewed ahead, so an order does not wait for it.
                if let Err(e) = state.client.token(ctx).await {
                    state.note(ctx, "renewal", &e);
                    if matches!(e, ApiError::Login(LoginError::Credentials)) {
                        ctx.wait_for(moli_i18n::tr!("pilotes.hyundai.identifiants_refuses", instance = ctx.instance()));
                        ctx.cancelled().await;
                        return Ok(());
                    }
                }
            }
            () = tokio::time::sleep_until(due_at) => {
                let now = Instant::now();
                for i in 0..state.cars.len() {
                    if state.cars[i].read_at.is_some_and(|at| at <= now) {
                        state.cars[i].read_at = None;
                        let read = state.read(ctx, i).await;
                        if let Some(since) = state.cars[i].asked_wake.take() {
                            let id = state.cars[i].id.clone();
                            let done = if read.is_ok() { "done" } else { "failed" };
                            order_state(ctx, &id, ("refresh", &Value::Text("wake".into())), done, since, None);
                        }
                        if let Err(e) = read {
                            state.note(ctx, "reading", &e);
                        }
                    }
                }
                state.follow(ctx).await;
            }
            Some(w) = woken_rx.recv() => {
                match w.result {
                    Ok(()) => {
                        let recent = state.cars.get(w.car).is_some_and(|t| t.car.recent());
                        if let Some(t) = state.cars.get_mut(w.car) {
                            t.read_at = Some(Instant::now() + if recent { WAKE_READ_DELAY } else { Duration::ZERO });
                        }
                    }
                    Err(why) => {
                        tracing::warn!(instance = %ctx.instance(), error = %why, "hyundai: the car did not wake");
                        if let Some(t) = state.cars.get_mut(w.car)
                            && let Some(since) = t.asked_wake.take()
                        {
                            let id = t.id.clone();
                            order_state(ctx, &id, ("refresh", &Value::Text("wake".into())), "failed", since, Some(&why));
                        }
                        ctx.warn(moli_i18n::tr!("pilotes.hyundai.reveil_echoue", why = why));
                    }
                }
            }
            cmd = ctx.next_command() => {
                let Some(cmd) = cmd else { return Ok(()) };
                state.command(ctx, cmd).await;
            }
        }
    }
}

#[cfg(test)]
mod tests;
