//! What Hyundai says about a car, read into Moli's values: the vehicle list,
//! the car's state (the « CCS2 » tree every car's cached state comes in, as
//! the library and Hyundai's app read it) and the parked position.
//!
//! An absent or out-of-range field is unknown (`Null`), never a made-up
//! value: Hyundai uses sentinels (255 for a tyre without reading, 4095 for a
//! range, a 12 V level the car flags unreliable).

use jiff::Timestamp;
use jiff::civil::DateTime;
use moli_core::Value;
use serde_json::Value as Json;

/// Hyundai's data time zone (the times it gives without a zone).
const DATA_ZONE: &str = "Europe/Berlin";

/// The car's engine, from the vehicle list's `type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Engine {
    Ev,
    Phev,
    Hev,
    Ice,
    Unknown,
}

impl Engine {
    fn of(kind: &str) -> Self {
        match kind {
            "EV" => Self::Ev,
            "PHEV" | "PE" => Self::Phev,
            "HV" => Self::Hev,
            "GN" => Self::Ice,
            _ => Self::Unknown,
        }
    }

    /// It charges from a plug.
    pub(crate) fn plugs_in(self) -> bool {
        matches!(self, Self::Ev | Self::Phev | Self::Unknown)
    }

    /// It has a tank.
    pub(crate) fn burns(self) -> bool {
        !matches!(self, Self::Ev)
    }
}

/// A car of the account, from `GET /api/v1/spa/vehicles`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Car {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) model: String,
    pub(crate) engine: Engine,
    /// `ccuCCS2ProtocolSupport`: 0 for the older connected cars, else the
    /// newer protocol (and its orders: hazard lights, windows…).
    pub(crate) ccs2: u8,
}

impl Car {
    pub(crate) fn recent(&self) -> bool {
        self.ccs2 != 0
    }
}

pub(crate) fn cars(answer: &Json) -> Vec<Car> {
    answer["resMsg"]["vehicles"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|v| {
                    let id = v["vehicleId"].as_str()?.to_owned();
                    let model = v["vehicleName"].as_str().unwrap_or("").to_owned();
                    let name = v["nickname"]
                        .as_str()
                        .filter(|n| !n.trim().is_empty())
                        .map_or_else(|| model.clone(), str::to_owned);
                    Some(Car {
                        id,
                        name,
                        model,
                        engine: Engine::of(v["type"].as_str().unwrap_or("")),
                        ccs2: v["ccuCCS2ProtocolSupport"]
                            .as_u64()
                            .and_then(|n| u8::try_from(n).ok())
                            .unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The value at a dotted path.
fn at<'a>(state: &'a Json, path: &str) -> &'a Json {
    path.split('.').fold(state, |node, key| &node[key])
}

fn number(state: &Json, path: &str) -> Option<f64> {
    let node = at(state, path);
    node.as_f64()
        .or_else(|| node.as_str().and_then(|s| s.trim().parse().ok()))
}

/// A whole number (Hyundai's codes and counts are small).
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn whole(n: f64) -> i64 {
    n.round() as i64
}

/// `n` is Hyundai's sentinel `value` (its fields are whole numbers).
fn is(n: f64, value: i64) -> bool {
    whole(n) == value && (n - n.round()).abs() < 1e-9
}

fn int(state: &Json, path: &str) -> Option<i64> {
    number(state, path).map(whole)
}

/// A flag: `true`/`false` or 0/1 (other codes mean « not on this car »).
fn flag(state: &Json, path: &str) -> Option<bool> {
    match at(state, path) {
        Json::Bool(b) => Some(*b),
        node => match node.as_i64() {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
    }
}

/// Any truthy value, as the library reads `bool(...)`; absent is unknown.
fn truthy(state: &Json, path: &str) -> Option<bool> {
    match at(state, path) {
        Json::Null => None,
        Json::Bool(b) => Some(*b),
        Json::Number(n) => Some(n.as_f64().is_some_and(|v| v != 0.0)),
        Json::String(s) => Some(!s.is_empty()),
        _ => Some(true),
    }
}

/// A heater's state: 1 on, 0 and 2 off.
fn heater(state: &Json, path: &str) -> Option<bool> {
    match at(state, path) {
        Json::Bool(b) => Some(*b),
        node => match node.as_i64() {
            Some(1) => Some(true),
            Some(0 | 2) => Some(false),
            _ => None,
        },
    }
}

fn percent(value: Option<f64>) -> Option<f64> {
    value.filter(|v| (0.0..=100.0).contains(v))
}

/// A range: 4095 (and 1023 for the electric part) mean « no reading ».
fn range(state: &Json, path: &str, ev: bool, miles: bool) -> Option<f64> {
    let d = number(state, path)?;
    if is(d, 4095) || (ev && is(d, 1023)) || !(0.0..=4094.0).contains(&d) {
        return None;
    }
    Some(if miles { (d * 1.609_344).round() } else { d })
}

/// The seat states, as Moli's choices (the app's codes).
pub(crate) const SEAT_STATES: [&str; 7] = [
    "off",
    "heat_low",
    "heat_medium",
    "heat_high",
    "cool_low",
    "cool_medium",
    "cool_high",
];

fn seat(state: &Json, path: &str) -> Option<&'static str> {
    Some(match int(state, path)? {
        0 | 2 => "off",
        1 => "on",
        3 => "cool_low",
        4 => "cool_medium",
        5 => "cool_high",
        6 => "heat_low",
        7 => "heat_medium",
        8 => "heat_high",
        _ => return None,
    })
}

/// The command code of a seat choice.
pub(crate) fn seat_code(choice: &str) -> i64 {
    match choice {
        "heat_low" => 6,
        "heat_medium" => 7,
        "heat_high" => 8,
        "cool_low" => 3,
        "cool_medium" => 4,
        "cool_high" => 5,
        _ => 0,
    }
}

/// A tyre's pressure, in bar, from the car's display unit (0 psi, 1 kPa in
/// steps of 5, 2 bar in tenths); 255 is « no reading ».
fn tyre(state: &Json, path: &str, unit: Option<i64>) -> Option<f64> {
    let raw = number(state, path).filter(|r| !is(*r, 255))?;
    let bar = match unit? {
        0 => raw * 0.068_947_6,
        1 => raw * 5.0 / 100.0,
        2 => raw * 0.1,
        _ => return None,
    };
    Some((bar * 100.0).round() / 100.0)
}

fn local(text: &str) -> Option<DateTime> {
    let digits = text.trim();
    if digits.len() != 14 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| digits[r].parse::<i64>().ok();
    DateTime::new(
        i16::try_from(n(0..4)?).ok()?,
        i8::try_from(n(4..6)?).ok()?,
        i8::try_from(n(6..8)?).ok()?,
        i8::try_from(n(8..10)?).ok()?,
        i8::try_from(n(10..12)?).ok()?,
        i8::try_from(n(12..14)?).ok()?,
        0,
    )
    .ok()
}

/// A compact `YYYYMMDDHHMMSS` time: `utc` says whether it is UTC (the
/// state's `Date`) or Hyundai's local time (positions).
pub(crate) fn compact_time(text: &str, utc: bool) -> Option<Timestamp> {
    let civil = local(text)?;
    let zone = if utc {
        jiff::tz::TimeZone::UTC
    } else {
        jiff::tz::TimeZone::get(DATA_ZONE).ok()?
    };
    civil.to_zoned(zone).ok().map(|z| z.timestamp())
}

fn stamp_parts(node: &Json) -> Option<Timestamp> {
    let n = |k: &str| node[k].as_i64().or_else(|| node[k].as_str()?.parse().ok());
    let civil = DateTime::new(
        i16::try_from(n("Year")?).ok()?,
        i8::try_from(n("Mon")?).ok()?,
        i8::try_from(n("Day")?).ok()?,
        i8::try_from(n("Hour")?).ok()?,
        i8::try_from(n("Min")?).ok()?,
        i8::try_from(n("Sec")?).ok()?,
        0,
    )
    .ok()?;
    let zone = jiff::tz::TimeZone::get(DATA_ZONE).ok()?;
    civil.to_zoned(zone).ok().map(|z| z.timestamp())
}

/// A position and when the car was there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Position {
    pub(crate) latitude: f64,
    pub(crate) longitude: f64,
    pub(crate) at: Option<Timestamp>,
}

fn valid(latitude: f64, longitude: f64) -> bool {
    (-90.0..=90.0).contains(&latitude)
        && (-180.0..=180.0).contains(&longitude)
        && !(latitude == 0.0 && longitude == 0.0)
}

/// The position inside the state.
pub(crate) fn position(state: &Json) -> Option<Position> {
    let latitude = number(state, "Location.GeoCoord.Latitude")?;
    let longitude = number(state, "Location.GeoCoord.Longitude")?;
    valid(latitude, longitude).then(|| Position {
        latitude,
        longitude,
        at: stamp_parts(at(state, "Location.TimeStamp")),
    })
}

/// The parked position (`location/park`, or `location` after a wake): under
/// `gpsDetail` or flat, its time in Hyundai's local time or `utc`.
pub(crate) fn parked(answer: &Json, utc: bool) -> Option<Position> {
    let msg = &answer["resMsg"];
    let detail = if msg["gpsDetail"].is_object() {
        &msg["gpsDetail"]
    } else {
        msg
    };
    let latitude = number(detail, "coord.lat")?;
    let longitude = number(detail, "coord.lon")?;
    valid(latitude, longitude).then(|| Position {
        latitude,
        longitude,
        at: detail["time"].as_str().and_then(|t| compact_time(t, utc)),
    })
}

/// When the car sent this state.
pub(crate) fn reported(state: &Json) -> Option<Timestamp> {
    state["Date"]
        .as_str()
        .and_then(|d| compact_time(d, true))
        .or_else(|| stamp_parts(at(state, "Location.TimeStamp")))
}

/// A warning the car gives, by its point.
pub(crate) const WARNINGS: [&str; 6] = [
    "tyre_warning",
    "washer_fluid_low",
    "brake_fluid_warning",
    "key_battery_low",
    "fuel_low",
    "battery_12v_warning",
];

/// The state, read: each point's value (`Null` when the car does not say).
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
pub(crate) fn readings(state: &Json, engine: Engine) -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Option<Value>)> = Vec::new();
    let f = |v: Option<f64>| v.map(Value::Float);
    let b = |v: Option<bool>| v.map(Value::Bool);
    let t = |v: Option<&'static str>| v.map(|s| Value::Text(s.into()));

    let miles = matches!(int(state, "Drivetrain.FuelSystem.DTE.Unit"), Some(2 | 3));
    out.push((
        "odometer",
        f(number(state, "Drivetrain.Odometer").filter(|v| *v >= 0.0)),
    ));
    out.push((
        "range",
        f(range(
            state,
            "Drivetrain.FuelSystem.DTE.Total",
            false,
            miles,
        )),
    ));
    if engine == Engine::Phev {
        out.push((
            "range_ev",
            f(range(state, "Drivetrain.FuelSystem.DTE.EV", true, miles)),
        ));
        out.push((
            "range_fuel",
            f(range(state, "Drivetrain.FuelSystem.DTE.ICE", false, miles)),
        ));
    }
    if engine.burns() {
        out.push((
            "fuel_level",
            f(percent(number(state, "Drivetrain.FuelSystem.FuelLevel"))),
        ));
        out.push((
            "fuel_low",
            b(truthy(state, "Drivetrain.FuelSystem.LowFuelWarning")),
        ));
    }
    let twelve = if int(state, "Electronics.Battery.SensorReliability") == Some(1) {
        None
    } else {
        percent(number(state, "Electronics.Battery.Level"))
    };
    out.push(("battery_12v", f(twelve)));
    out.push((
        "battery_12v_warning",
        b(truthy(state, "Electronics.Battery.Auxiliary.FailWarning")),
    ));
    out.push(("ready", b(truthy(state, "DrivingReady"))));

    if engine.plugs_in() {
        out.push((
            "battery",
            f(percent(number(
                state,
                "Green.BatteryManagement.BatteryRemain.Ratio",
            ))),
        ));
        out.push((
            "battery_health",
            f(number(state, "Green.BatteryManagement.SoH.Ratio")
                .filter(|v| *v > 0.0 && *v <= 100.0)),
        ));
        let charging_state = int(state, "Green.ChargingInformation.Charging.State");
        let fastening = int(state, "Green.ChargingInformation.ConnectorFastening.State");
        let remain = number(state, "Green.ChargingInformation.Charging.RemainTime");
        let charging = if charging_state == Some(0) || fastening == Some(0) {
            Some(false)
        } else {
            remain.map(|r| r > 0.0)
        };
        out.push(("charging", b(charging)));
        let lock = int(state, "Green.ChargingConnector.LockState");
        let plugged = match fastening {
            Some(1) => Some(true),
            Some(0) if lock == Some(0) => Some(false),
            Some(0) if lock.is_none() && matches!(charging_state, Some(0) | None) => Some(false),
            _ => None,
        };
        out.push(("plugged", b(plugged)));
        out.push((
            "charge_power",
            f(number(state, "Green.Electric.SmartGrid.RealTimePower")
                .filter(|p| *p >= 0.0)
                .map(|kw| (kw * 1000.0).round())),
        ));
        out.push(("charge_remaining", f(remain.filter(|r| *r >= 0.0))));
        out.push((
            "charge_limit_ac",
            f(percent(number(
                state,
                "Green.ChargingInformation.TargetSoC.Standard",
            ))),
        ));
        out.push((
            "charge_limit_dc",
            f(percent(number(
                state,
                "Green.ChargingInformation.TargetSoC.Quick",
            ))),
        ));
        out.push((
            "charging_current",
            t(
                match int(
                    state,
                    "Green.ChargingInformation.ElectricCurrentLevel.State",
                ) {
                    Some(1) => Some("100"),
                    Some(2) => Some("90"),
                    Some(3) => Some("60"),
                    _ => None,
                },
            ),
        ));
        out.push((
            "charge_port_open",
            b(heater(state, "Green.ChargingDoor.State")),
        ));
        out.push((
            "v2l_limit",
            f(percent(number(
                state,
                "Green.Electric.SmartGrid.VehicleToLoad.DischargeLimitation.SoC",
            ))),
        ));
    }

    // Doors: `Lock` true is unlocked (the library's reading). The car is
    // locked when its four doors are; the first door unknown or open says.
    let doors = ["Row1.Driver", "Row1.Passenger", "Row2.Left", "Row2.Right"];
    let mut locked = Some(true);
    for door in doors {
        let this = truthy(state, &format!("Cabin.Door.{door}.Lock")).map(|open| !open);
        if this != Some(true) {
            locked = this;
            break;
        }
    }
    out.push(("locked", b(locked)));
    for (key, door) in [
        ("door_front_left", doors[0]),
        ("door_front_right", doors[1]),
        ("door_rear_left", doors[2]),
        ("door_rear_right", doors[3]),
    ] {
        out.push((key, b(truthy(state, &format!("Cabin.Door.{door}.Open")))));
    }
    out.push(("trunk_open", b(truthy(state, "Body.Trunk.Open"))));
    out.push(("hood_open", b(truthy(state, "Body.Hood.Open"))));
    for (key, window) in [
        ("window_front_left", doors[0]),
        ("window_front_right", doors[1]),
        ("window_rear_left", doors[2]),
        ("window_rear_right", doors[3]),
    ] {
        // A window left ajar has `Open` 0 and an `OpenLevel`: it is open.
        let open = truthy(state, &format!("Cabin.Window.{window}.Open"));
        let level = truthy(state, &format!("Cabin.Window.{window}.OpenLevel"));
        let value = match (open, level) {
            (None, None) => None,
            (o, l) => Some(o.unwrap_or(false) || l.unwrap_or(false)),
        };
        out.push((key, b(value)));
    }
    out.push(("sunroof_open", b(flag(state, "Body.Sunroof.Glass.Open"))));

    let unit = int(state, "Chassis.Axle.Tire.PressureUnit");
    for (key, axle) in [
        ("tyre_front_left", "Row1.Left"),
        ("tyre_front_right", "Row1.Right"),
        ("tyre_rear_left", "Row2.Left"),
        ("tyre_rear_right", "Row2.Right"),
    ] {
        out.push((
            key,
            f(tyre(
                state,
                &format!("Chassis.Axle.{axle}.Tire.Pressure"),
                unit,
            )),
        ));
    }
    let low = [
        "Tire",
        "Row1.Left.Tire",
        "Row1.Right.Tire",
        "Row2.Left.Tire",
        "Row2.Right.Tire",
    ]
    .iter()
    .map(|p| truthy(state, &format!("Chassis.Axle.{p}.PressureLow")))
    .collect::<Vec<_>>();
    out.push((
        "tyre_warning",
        b(low
            .iter()
            .any(Option::is_some)
            .then(|| low.contains(&Some(true)))),
    ));

    out.push((
        "climate",
        b(number(state, "Cabin.HVAC.Row1.Driver.Blower.SpeedLevel").map(|s| s > 0.0)),
    ));
    out.push((
        "defrost",
        b(heater(state, "Body.Windshield.Front.Defog.State")),
    ));
    out.push((
        "rear_window_heat",
        b(heater(state, "Body.Windshield.Rear.Defog.State")),
    ));
    out.push((
        "steering_wheel_heat",
        b(heater(state, "Cabin.SteeringWheel.Heat.State")),
    ));
    for (key, place) in [
        ("seat_front_left", "Row1.Driver"),
        ("seat_front_right", "Row1.Passenger"),
        ("seat_rear_left", "Row2.Left"),
        ("seat_rear_right", "Row2.Right"),
    ] {
        out.push((
            key,
            t(seat(state, &format!("Cabin.Seat.{place}.Climate.State"))),
        ));
    }
    let outside = (int(state, "Cabin.HVAC.OutsideTemperature.Unit") == Some(0))
        .then(|| number(state, "Cabin.HVAC.OutsideTemperature.Value"))
        .flatten();
    out.push(("outside_temperature", f(outside)));

    out.push((
        "washer_fluid_low",
        b(truthy(state, "Body.Windshield.Front.WasherFluid.LevelLow")),
    ));
    out.push((
        "brake_fluid_warning",
        b(truthy(state, "Chassis.Brake.Fluid.Warning")),
    ));
    out.push((
        "key_battery_low",
        b(truthy(state, "Electronics.FOB.LowBattery")),
    ));

    out.into_iter()
        .map(|(k, v)| (k, v.unwrap_or(Value::Null)))
        .collect()
}

// ------------------------------------------------------------ departures

/// One planned departure: the car is charged and, if asked, warmed for it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Departure {
    pub(crate) enabled: bool,
    /// `HH:MM`.
    pub(crate) time: String,
    /// 0 = Sunday … 6 = Saturday (Hyundai's order).
    pub(crate) days: Vec<u8>,
    pub(crate) climate: bool,
    pub(crate) temperature: f64,
    pub(crate) defrost: bool,
}

/// The car's departures and off-peak charging, as one value (the car page
/// shows and sends it whole: Hyundai takes it whole).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Schedule {
    /// Charging follows the plan (`reservFlag`).
    pub(crate) charging: bool,
    /// Off-peak hours only, rather than off-peak hours first.
    pub(crate) offpeak_only: bool,
    pub(crate) offpeak_start: String,
    pub(crate) offpeak_end: String,
    pub(crate) departures: Vec<Departure>,
}

const DAY_KEYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

fn hour_minute(text: &str) -> Option<(u32, u32)> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

fn clock_of(hour: Option<i64>, minute: Option<i64>) -> Option<String> {
    let (h, m) = (hour?, minute?);
    // 31:70 is Hyundai's « not set ».
    ((0..24).contains(&h) && (0..60).contains(&m)).then(|| format!("{h:02}:{m:02}"))
}

/// The 12-hour `hhmm` and the half of the day, as Hyundai takes a time.
fn twelve(text: &str) -> Json {
    let (h, m) = hour_minute(text).unwrap_or((0, 0));
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    serde_json::json!({"time": format!("{h12:02}{m:02}"), "timeSection": u8::from(h >= 12)})
}

impl Schedule {
    /// What the car page sends, checked.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let mut s: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if s.departures.len() != 2 {
            return Err("two departures expected".into());
        }
        for time in [&s.offpeak_start, &s.offpeak_end]
            .into_iter()
            .chain(s.departures.iter().map(|d| &d.time))
        {
            if hour_minute(time).is_none() {
                return Err(format!("bad time {time:?}"));
            }
        }
        for d in &mut s.departures {
            if d.days.iter().any(|day| *day > 6) {
                return Err("days are 0 (Sunday) to 6".into());
            }
            d.days.sort_unstable();
            d.days.dedup();
            // Hyundai's range for a departure's warming.
            d.temperature = ((d.temperature * 2.0).round() / 2.0).clamp(17.0, 27.0);
        }
        Ok(s)
    }

    /// The plan the car keeps, from its state; `None` when it gives none.
    pub(crate) fn from_state(state: &Json) -> Option<Self> {
        let reservation = at(state, "Green.Reservation");
        let first = &reservation["Departure"]["Schedule1"];
        if !first.is_object() {
            return None;
        }
        let departure = |n: usize| {
            let sched = &reservation["Departure"][format!("Schedule{n}")];
            let climate = if sched["Climate"].is_object() {
                &sched["Climate"]
            } else if n == 1 {
                &reservation["Departure"]["Climate"]
            } else {
                &Json::Null
            };
            let activation = if n == 2 && !sched["Activation"].is_null() {
                &sched["Activation"]
            } else {
                &climate["Activation"]
            };
            Departure {
                enabled: truthy(sched, "Enable").unwrap_or(false),
                time: clock_of(int(sched, "Hour"), int(sched, "Min"))
                    .unwrap_or_else(|| "07:00".into()),
                days: (0u8..7)
                    .filter(|i| sched[DAY_KEYS[usize::from(*i)]].as_i64() == Some(1))
                    .collect(),
                climate: activation.as_i64().is_some_and(|a| a != 0)
                    || activation.as_bool() == Some(true),
                temperature: number(climate, "Temperature").unwrap_or(21.0),
                defrost: truthy(climate, "Defrost").unwrap_or(false),
            }
        };
        let off = &reservation["OffPeakTime"];
        let mode = int(off, "Mode");
        Some(Self {
            charging: matches!(mode, Some(2 | 3)),
            offpeak_only: mode == Some(3),
            offpeak_start: clock_of(int(off, "StartHour"), int(off, "StartMin"))
                .unwrap_or_else(|| "22:00".into()),
            offpeak_end: clock_of(int(off, "EndHour"), int(off, "EndMin"))
                .unwrap_or_else(|| "06:00".into()),
            departures: vec![departure(1), departure(2)],
        })
    }

    pub(crate) fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Hyundai's body (`ccs2/reservation/chargehvac`, the library's
    /// « combined » path, the same for every protocol).
    pub(crate) fn payload(&self) -> Json {
        let mut body = serde_json::Map::new();
        for (i, d) in self.departures.iter().enumerate() {
            body.insert(
                format!("reservChargeInfo{}", i + 1),
                serde_json::json!({
                    "reservChargeSet": d.enabled,
                    "reservInfo": {"day": d.days, "time": twelve(&d.time)},
                    "reservFatcSet": {
                        "airCtrl": u8::from(d.climate),
                        "airTemp": {"value": format!("{:.1}", d.temperature), "hvacTempType": 1, "unit": 0},
                        "heating1": 0,
                        "defrost": d.defrost,
                    },
                }),
            );
        }
        body.insert(
            "offPeakPowerInfo".into(),
            serde_json::json!({
                "offPeakPowerTime1": {"endtime": twelve(&self.offpeak_end), "starttime": twelve(&self.offpeak_start)},
                // 2: off-peak only, 1: off-peak first (the apps' meaning).
                "offPeakPowerFlag": if self.offpeak_only { 2 } else { 1 },
            }),
        );
        body.insert(
            "reservFlag".into(),
            serde_json::json!(u8::from(self.charging)),
        );
        Json::Object(body)
    }
}

// ------------------------------------------------------------ driving

fn kwh(node: &Json, key: &str) -> Option<f64> {
    number(node, key)
        .filter(|v| *v >= 0.0)
        .map(|wh| (wh / 100.0).round() / 10.0)
}

fn compact_day(text: &str) -> Option<String> {
    let t = text.trim();
    (t.len() == 8 && t.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{}-{}-{}", &t[0..4], &t[4..6], &t[6..8]))
}

/// A history row's distance and energy, with its parts (Hyundai's names:
/// motor, climate, on-board electronics `eDPwrCsp`, battery care, regenerated).
fn energy_row(d: &Json) -> Json {
    serde_json::json!({
        "km": number(d, "calculativeOdo").map(|k| (k * 10.0).round() / 10.0),
        "kwh": kwh(d, "totalPwrCsp"),
        "motor_kwh": kwh(d, "motorPwrCsp"),
        "climate_kwh": kwh(d, "climatePwrCsp"),
        "electronics_kwh": kwh(d, "eDPwrCsp").or_else(|| kwh(d, "edPwrCsp")),
        "battery_care_kwh": kwh(d, "batteryMgPwrCsp"),
        "regen_kwh": kwh(d, "regenPwr"),
    })
}

fn compact_month(text: &str) -> Option<String> {
    let t = text.trim();
    (t.len() == 6 && t.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{}-{}", &t[0..4], &t[4..6]))
}

/// The driving history (`drvhistory`). As Hyundai answers it (seen on a
/// 2022 IONIQ 5): `drivingInfo` period 0 is the sum of the months it keeps,
/// period 1 the average of a day driven; `drivingInfoDetail` is month by
/// month in the « all time » answer, day by day in the « 30 days » one.
pub(crate) fn driving(all_time: &Json, days: &Json) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    let text = |j: Json| Value::Text(j.to_string().into());
    let info = |answer: &Json, period: i64| {
        answer["resMsg"]["drivingInfo"].as_array().and_then(|l| {
            l.iter()
                .find(|i| int(i, "drivingPeriod") == Some(period))
                .cloned()
        })
    };
    let months: Vec<Json> = all_time["resMsg"]["drivingInfoDetail"]
        .as_array()
        .map(|l| {
            let mut rows: Vec<Json> = l
                .iter()
                .filter_map(|d| {
                    let mut row = energy_row(d);
                    row["month"] = Json::from(compact_month(d["drivingDate"].as_str()?)?);
                    Some(row)
                })
                .collect();
            rows.sort_by(|a, b| a["month"].as_str().cmp(&b["month"].as_str()));
            rows
        })
        .unwrap_or_default();
    let total = info(all_time, 0).or_else(|| info(days, 0));
    let average = info(all_time, 1).or_else(|| info(days, 1));
    if total.is_some() || average.is_some() {
        out.push((
            "driving_summary",
            text(serde_json::json!({
                "total": total.as_ref().map(energy_row),
                "average_day": average.as_ref().map(energy_row),
                "from": months.first().map(|m| m["month"].clone()),
                "to": months.last().map(|m| m["month"].clone()),
            })),
        ));
    }
    if !months.is_empty() {
        out.push(("driving_months", text(Json::Array(months))));
    }
    if let Some(list) = days["resMsg"]["drivingInfoDetail"].as_array() {
        let mut rows: Vec<Json> = list
            .iter()
            .filter_map(|d| {
                let mut row = energy_row(d);
                row["date"] = Json::from(compact_day(d["drivingDate"].as_str()?)?);
                Some(row)
            })
            .collect();
        rows.sort_by(|a, b| a["date"].as_str().cmp(&b["date"].as_str()));
        out.push(("driving_days", text(Json::Array(rows))));
    }
    out
}

/// A month of trips (`tripinfo`, `tripPeriodType` 0), `yyyymm` asked.
pub(crate) fn trips_month(answer: &Json, yyyymm: &str) -> Option<Value> {
    let m = &answer["resMsg"];
    if !m.is_object() {
        return None;
    }
    let days: Vec<Json> = m["tripDayList"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|d| {
                    Some(serde_json::json!({
                        "date": compact_day(d["tripDayInMonth"].as_str()?)?,
                        "trips": number(d, "tripCntDay"),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let month = if yyyymm.len() == 6 {
        format!("{}-{}", &yyyymm[..4], &yyyymm[4..])
    } else {
        yyyymm.to_owned()
    };
    Some(Value::Text(
        serde_json::json!({
            "month": month,
            "km": number(m, "tripDist"),
            "drive_min": number(m, "tripDrvTime"),
            "idle_min": number(m, "tripIdleTime"),
            "avg_kmh": number(m, "tripAvgSpeed"),
            "max_kmh": number(m, "tripMaxSpeed"),
            "days": days,
        })
        .to_string()
        .into(),
    ))
}

fn trip_figures(t: &Json) -> Json {
    serde_json::json!({
        "km": number(t, "tripDist"),
        "drive_min": number(t, "tripDrvTime"),
        "idle_min": number(t, "tripIdleTime"),
        "avg_kmh": number(t, "tripAvgSpeed"),
        "max_kmh": number(t, "tripMaxSpeed"),
    })
}

/// When a trip ended: Hyundai gives its start and its driving and idle
/// minutes, not its end (`HH:MM`, estimated).
fn trip_end(start: &str, drive: Option<f64>, idle: Option<f64>) -> Option<String> {
    if start.len() < 4 {
        return None;
    }
    let h: i64 = start[..2].parse().ok()?;
    let m: i64 = start[2..4].parse().ok()?;
    let minutes = whole(drive? + idle.unwrap_or(0.0));
    let end = (h * 60 + m + minutes).rem_euclid(24 * 60);
    Some(format!("{:02}:{:02}", end / 60, end % 60))
}

/// A day's trips (`tripinfo`, `tripPeriodType` 1), `date` asked
/// (`YYYY-MM-DD`): the day's figures and each trip's.
pub(crate) fn trips_day(answer: &Json, date: &str) -> Option<Value> {
    let list = answer["resMsg"]["dayTripList"].as_array()?;
    let day = list.first();
    let trips: Vec<Json> = day
        .and_then(|d| d["tripList"].as_array())
        .map(|l| {
            let mut rows: Vec<Json> = l
                .iter()
                .map(|t| {
                    let start = t["tripTime"].as_str().unwrap_or("");
                    let mut row = trip_figures(t);
                    row["time"] = Json::from(if start.len() >= 4 {
                        format!("{}:{}", &start[..2], &start[2..4])
                    } else {
                        String::new()
                    });
                    row["end"] = Json::from(trip_end(
                        start,
                        number(t, "tripDrvTime"),
                        number(t, "tripIdleTime"),
                    ));
                    row
                })
                .collect();
            rows.sort_by(|a, b| a["time"].as_str().cmp(&b["time"].as_str()));
            rows
        })
        .unwrap_or_default();
    Some(Value::Text(
        serde_json::json!({
            "date": date,
            "day": day.map(trip_figures),
            "trips": trips,
        })
        .to_string()
        .into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn times_are_read_in_their_zone() {
        assert_eq!(
            compact_time("20261128130000", true).unwrap().to_string(),
            "2026-11-28T13:00:00Z"
        );
        // Hyundai's local time, winter: one hour ahead of UTC.
        assert_eq!(
            compact_time("20261128140000", false).unwrap().to_string(),
            "2026-11-28T13:00:00Z"
        );
        assert!(compact_time("2026", true).is_none());
    }

    #[test]
    fn sentinels_are_unknown_not_values() {
        let state = json!({
            "Drivetrain": {"FuelSystem": {"DTE": {"Total": 4095, "Unit": 1}}},
            "Electronics": {"Battery": {"Level": 255}},
            "Chassis": {"Axle": {"Tire": {"PressureUnit": 2}, "Row1": {"Left": {"Tire": {"Pressure": 255}}}}},
            "Green": {"BatteryManagement": {"SoH": {"Ratio": 0}}}
        });
        let r: std::collections::HashMap<_, _> = readings(&state, Engine::Ev).into_iter().collect();
        assert_eq!(r["range"], Value::Null);
        assert_eq!(r["battery_12v"], Value::Null);
        assert_eq!(r["tyre_front_left"], Value::Null);
        assert_eq!(r["battery_health"], Value::Null);
        assert!(!r.contains_key("fuel_level"), "an EV has no tank");
    }

    #[test]
    fn a_window_ajar_is_open_and_one_open_door_lock_unlocks_the_car() {
        let state = json!({"Cabin": {
            "Window": {"Row1": {"Driver": {"Open": 0, "OpenLevel": 2}, "Passenger": {"Open": 0, "OpenLevel": 0}}},
            "Door": {"Row1": {"Driver": {"Lock": false}, "Passenger": {"Lock": true}},
                     "Row2": {"Left": {"Lock": false}, "Right": {"Lock": false}}}
        }});
        let r: std::collections::HashMap<_, _> = readings(&state, Engine::Ev).into_iter().collect();
        assert_eq!(r["window_front_left"], Value::Bool(true));
        assert_eq!(r["window_front_right"], Value::Bool(false));
        assert_eq!(r["window_rear_left"], Value::Null);
        assert_eq!(r["locked"], Value::Bool(false));
    }

    #[test]
    fn tyres_come_back_in_bar_whatever_the_cars_unit() {
        let state = |unit: i64, raw: i64| json!({"Chassis": {"Axle": {"Tire": {"PressureUnit": unit}, "Row1": {"Left": {"Tire": {"Pressure": raw}}}}}});
        assert_eq!(
            tyre(
                &state(2, 27),
                "Chassis.Axle.Row1.Left.Tire.Pressure",
                Some(2)
            ),
            Some(2.7)
        );
        assert_eq!(
            tyre(
                &state(1, 51),
                "Chassis.Axle.Row1.Left.Tire.Pressure",
                Some(1)
            ),
            Some(2.55)
        );
        assert_eq!(
            tyre(
                &state(0, 38),
                "Chassis.Axle.Row1.Left.Tire.Pressure",
                Some(0)
            ),
            Some(2.62)
        );
        assert_eq!(
            tyre(
                &state(3, 38),
                "Chassis.Axle.Row1.Left.Tire.Pressure",
                Some(3)
            ),
            None
        );
    }

    #[test]
    fn the_parked_position_is_read_flat_or_nested() {
        let nested = json!({"resMsg": {"gpsDetail": {"coord": {"lat": 48.85, "lon": 2.35}, "time": "20261128140000"}}});
        let flat =
            json!({"resMsg": {"coord": {"lat": 48.85, "lon": 2.35}, "time": "20261128140000"}});
        let a = parked(&nested, false).unwrap();
        assert_eq!(a, parked(&flat, false).unwrap());
        assert_eq!(a.at.unwrap().to_string(), "2026-11-28T13:00:00Z");
        assert!(parked(&json!({"resMsg": {"coord": {"lat": 0, "lon": 0}}}), false).is_none());
    }

    #[test]
    fn the_vehicle_list_says_engine_and_protocol() {
        let list = json!({"resMsg": {"vehicles": [
            {"vehicleId": "v-1", "nickname": "", "vehicleName": "IONIQ 5", "type": "EV", "ccuCCS2ProtocolSupport": 0},
            {"vehicleId": "v-2", "nickname": "Bleue", "vehicleName": "TUCSON", "type": "PE", "ccuCCS2ProtocolSupport": 1}
        ]}});
        let cars = cars(&list);
        assert_eq!(cars[0].name, "IONIQ 5");
        assert!(!cars[0].recent());
        assert_eq!(
            (cars[1].name.as_str(), cars[1].engine, cars[1].recent()),
            ("Bleue", Engine::Phev, true)
        );
    }
}
