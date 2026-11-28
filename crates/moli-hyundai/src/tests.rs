use std::collections::{BTreeSet, HashMap};

use moli_core::{InstanceId, Semantic, Value};
use serde_json::{Value as Json, json};

use super::*;
use crate::model::Engine;

fn fixture(name: &str) -> Json {
    let text = match name {
        "vehicles" => include_str!("../../../integrations/hyundai/fixtures/vehicles.json"),
        "latest" => include_str!("../../../integrations/hyundai/fixtures/carstatus-latest-ev.json"),
        "park" => include_str!("../../../integrations/hyundai/fixtures/location-park.json"),
        "records" => {
            include_str!("../../../integrations/hyundai/fixtures/notification-records.json")
        }
        _ => unreachable!(),
    };
    serde_json::from_str(text).unwrap()
}

fn ioniq(ccs2: u8) -> Car {
    Car {
        id: "00000000-0000-4000-8000-000000000001".into(),
        name: "IONIQ 5".into(),
        model: "IONIQ 5".into(),
        engine: Engine::Ev,
        ccs2,
    }
}

fn readings() -> HashMap<&'static str, Value> {
    let latest = fixture("latest");
    model::readings(&latest["resMsg"]["state"]["Vehicle"], Engine::Ev)
        .into_iter()
        .collect()
}

#[test]
fn an_electric_cars_state_reads_into_moli_values() {
    let r = readings();
    assert_eq!(r["battery"], Value::Float(72.5));
    assert_eq!(r["battery_12v"], Value::Float(86.0));
    assert_eq!(r["battery_health"], Value::Float(98.0));
    assert_eq!(r["range"], Value::Float(312.0));
    assert_eq!(r["odometer"], Value::Float(41_250.0));
    assert_eq!(r["charging"], Value::Bool(true));
    assert_eq!(r["plugged"], Value::Bool(true));
    assert_eq!(r["charge_power"], Value::Float(7200.0));
    assert_eq!(r["charge_remaining"], Value::Float(95.0));
    assert_eq!(r["charge_limit_ac"], Value::Float(80.0));
    assert_eq!(r["charge_limit_dc"], Value::Float(90.0));
    assert_eq!(r["charging_current"], Value::Text("100".into()));
    assert_eq!(r["charge_port_open"], Value::Bool(true));
    assert_eq!(r["locked"], Value::Bool(true));
    assert_eq!(r["door_rear_right"], Value::Bool(true));
    assert_eq!(r["door_front_left"], Value::Bool(false));
    assert_eq!(r["window_front_left"], Value::Bool(false));
    assert_eq!(r["sunroof_open"], Value::Null, "2 means no sunroof");
    assert_eq!(r["tyre_rear_left"], Value::Float(2.8));
    assert_eq!(r["tyre_warning"], Value::Bool(false));
    assert_eq!(r["climate"], Value::Bool(false));
    assert_eq!(r["seat_front_right"], Value::Text("heat_low".into()));
    assert_eq!(r["outside_temperature"], Value::Float(6.5));
    assert_eq!(r["washer_fluid_low"], Value::Bool(true));
    assert!(!r.contains_key("fuel_level"));
    let state = &fixture("latest")["resMsg"]["state"]["Vehicle"];
    assert_eq!(
        model::reported(state).unwrap().to_string(),
        "2026-11-28T13:05:00Z"
    );
    let p = model::position(state).unwrap();
    assert_eq!((p.latitude, p.longitude), (48.85, 2.35));
    let park = model::parked(&fixture("park"), false).unwrap();
    assert_eq!(park.at.unwrap().to_string(), "2026-11-28T13:03:00Z");
}

#[test]
fn the_account_lists_its_cars() {
    let cars = model::cars(&fixture("vehicles"));
    assert_eq!(cars, vec![ioniq(0)]);
}

#[test]
fn orders_records_say_their_outcome() {
    let records = fixture("records");
    let id = |n: u8| format!("00000000-0000-4000-8000-0000000000d{n}");
    assert_eq!(record_result(&records, &id(1)).as_deref(), Some("success"));
    assert_eq!(record_result(&records, &id(2)), None, "still pending");
    assert_eq!(record_result(&records, &id(3)).as_deref(), Some("fail"));
    assert_eq!(record_result(&records, "unknown"), None);
}

fn keys(points: &[moli_core::PointSpec]) -> BTreeSet<String> {
    points.iter().map(|p| p.key.to_string()).collect()
}

#[test]
fn a_car_offers_what_it_reports_and_the_orders_its_protocol_takes() {
    let known: BTreeSet<&'static str> = ["battery", "range", "locked", "v2l_limit"].into();
    let older = car_points(&ioniq(0), false, &known);
    let k = keys(&older);
    for key in [
        "locked",
        "climate",
        "charging",
        "charge_limit_ac",
        "refresh",
        "battery",
        "range",
        "climate_temperature",
        "climate_seat_front_left",
        "alert",
        "updated",
        // What Hyundai's app offers an older car too: tried.
        "hazard",
        "valet",
        "charging_current",
        "charge_port_open",
        "climate_max",
        "schedule",
    ] {
        assert!(k.contains(key), "{key}");
    }
    for key in ["windows", "latitude", "fuel_level", "trips_today"] {
        assert!(!k.contains(key), "{key} is not for this car");
    }
    let lock = older.iter().find(|p| &*p.key == "locked").unwrap();
    assert_eq!(
        lock.semantic,
        Semantic::Lock,
        "the guard knows a lock by it"
    );
    assert!(lock.access.write);
    let refresh = older.iter().find(|p| &*p.key == "refresh").unwrap();
    assert!(
        !refresh.access.read && refresh.access.write,
        "a button, not a state"
    );

    let newer = keys(&car_points(&ioniq(1), true, &known));
    for key in [
        "hazard",
        "windows",
        "valet",
        "charging_current",
        "charge_port_open",
        "v2l_limit",
        "latitude",
        "longitude",
        "location_updated",
    ] {
        assert!(newer.contains(key), "{key}");
    }
}

#[test]
fn writes_become_orders() {
    let none = |_: &str| None;
    assert_eq!(
        plan("locked", &Value::Bool(false), none),
        Ok(Order::Lock(false))
    );
    assert_eq!(
        plan("climate", &Value::Bool(true), none),
        Ok(Order::Climate(true))
    );
    assert_eq!(
        plan("charge_limit_ac", &Value::Int(70), |k| (k
            == "charge_limit_dc")
            .then_some(Value::Float(90.0))),
        Ok(Order::Limits { ac: 70, dc: 90 })
    );
    assert_eq!(
        plan("charge_limit_dc", &Value::Int(80), none),
        Ok(Order::Limits { ac: 80, dc: 80 })
    );
    assert_eq!(
        plan("charging_current", &Value::Text("60".into()), none),
        Ok(Order::Current(3))
    );
    assert_eq!(
        plan("windows", &Value::Text("vent".into()), none),
        Ok(Order::Windows(2))
    );
    assert_eq!(
        plan("hazard", &Value::Text("lights_horn".into()), none),
        Ok(Order::Hazard { horn: true })
    );
    assert_eq!(
        plan("refresh", &Value::Text("wake".into()), none),
        Ok(Order::Wake)
    );
    assert!(matches!(
        plan("climate_minutes", &Value::Int(10), none),
        Ok(Order::Setting(..))
    ));
    assert!(plan("odometer", &Value::Int(1), none).is_err());
}

#[test]
fn climate_settings_are_kept_and_sent() {
    let mut s = Settings::default();
    assert!(s.set("climate_temperature", &Value::Float(22.3)));
    assert!(s.set("climate_minutes", &Value::Int(15)));
    assert!(s.set("climate_defrost", &Value::Bool(true)));
    assert!(s.set("climate_heating", &Value::Bool(true)));
    assert!(s.set("climate_steering_wheel", &Value::Text("high".into())));
    assert!(s.set(
        "climate_seat_front_left",
        &Value::Text("heat_medium".into())
    ));
    assert!(!s.set("locked", &Value::Bool(true)));
    assert!((s.temperature - 22.5).abs() < 1e-9);
    let text = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);

    // Newer cars: the CCS2 body, with the PIN's token.
    let call = call_of(&Order::Climate(true), &ioniq(1), &s, "dev").unwrap();
    assert_eq!(
        call.path,
        "/api/v2/spa/vehicles/00000000-0000-4000-8000-000000000001/ccs2/control/temperature"
    );
    assert!(call.control);
    let body = call.body.unwrap();
    assert_eq!(body["command"], "start");
    assert_eq!(body["hvacTemp"], json!(22.5));
    assert_eq!(body["ignitionDuration"], 15);
    assert_eq!(body["strgWhlHeating"], 2);
    assert_eq!(body["sideRearMirrorHeating"], 1);
    assert_eq!(body["windshieldFrontDefogState"], true);
    assert_eq!(body["seatClimateInfo"]["drvSeatClimateState"], 7);
    assert_eq!(body["seatClimateInfo"]["psgSeatClimateState"], 0);

    // Older cars: the index of the temperature in hexadecimal, no PIN.
    let call = call_of(&Order::Climate(true), &ioniq(0), &s, "dev").unwrap();
    assert_eq!(
        call.path,
        "/api/v1/spa/vehicles/00000000-0000-4000-8000-000000000001/control/temperature"
    );
    assert!(!call.control);
    let body = call.body.unwrap();
    assert_eq!(
        body["tempCode"], "11H",
        "22.5 °C is the 17th half degree from 14"
    );
    assert_eq!(body["options"]["igniOnDuration"], 15);
    assert_eq!(body["options"]["heating1"], 1);
    assert_eq!(body["options"]["wheelHeating"], 2);
    assert_eq!(body["options"]["seatHeaterVentCMD"]["drvSeatOptCmd"], 7);
    let plain = call_of(
        &Order::Climate(true),
        &ioniq(0),
        &Settings::default(),
        "dev",
    )
    .unwrap()
    .body
    .unwrap();
    assert_eq!(plain["tempCode"], "0EH");
    assert!(plain["options"].get("seatHeaterVentCMD").is_none());
}

#[test]
fn each_order_goes_where_the_library_sends_it() {
    let s = Settings::default();
    let older = ioniq(0);
    let newer = ioniq(1);
    let lock = call_of(&Order::Lock(true), &older, &s, "dev").unwrap();
    assert!(lock.path.ends_with("/control/door") && !lock.control);
    assert_eq!(
        lock.body.unwrap(),
        json!({"action": "close", "deviceId": "dev"})
    );
    let unlock = call_of(&Order::Lock(false), &newer, &s, "dev").unwrap();
    assert!(unlock.path.ends_with("/ccs2/control/door") && unlock.control);
    assert_eq!(unlock.body.unwrap(), json!({"command": "open"}));
    let charge = call_of(&Order::Charge(true), &newer, &s, "dev").unwrap();
    assert!(charge.path.starts_with("/api/v2/") && charge.path.ends_with("/ccs2/control/charge"));
    let limits = call_of(&Order::Limits { ac: 80, dc: 90 }, &older, &s, "dev").unwrap();
    assert_eq!(
        limits.body.unwrap()["targetSOClist"],
        json!([{"plugType": 0, "targetSOClevel": 90}, {"plugType": 1, "targetSOClevel": 80}])
    );
    let horn = call_of(&Order::Hazard { horn: true }, &newer, &s, "dev").unwrap();
    assert!(horn.path.ends_with("/ccs2/control/hornlight") && horn.control);
    let windows = call_of(&Order::Windows(1), &newer, &s, "dev").unwrap();
    assert_eq!(windows.body.unwrap()["frontLeft"], 1);
    assert!(call_of(&Order::Wake, &newer, &s, "dev").is_none());
}

#[test]
fn the_device_says_its_maker_and_model() {
    let d = device(&InstanceId::from("hyundai"), &ioniq(0), Vec::new());
    assert_eq!(
        d.id.as_str(),
        "hyundai:car_00000000000040008000000000000001"
    );
    assert_eq!(d.manufacturer.as_deref(), Some("Hyundai"));
    assert_eq!(d.model.as_deref(), Some("IONIQ 5"));
}

#[test]
fn every_point_has_its_words_in_both_languages() {
    let known: BTreeSet<&'static str> = model::readings(
        &fixture("latest")["resMsg"]["state"]["Vehicle"],
        Engine::Phev,
    )
    .into_iter()
    .map(|(k, _)| k)
    .chain(
        model::readings(&Json::Null, Engine::Ice)
            .into_iter()
            .map(|(k, _)| k),
    )
    .chain(DRIVING_POINTS)
    .collect();
    for language in ["fr", "en"] {
        assert!(moli_i18n::set_language(language));
        for p in car_points(&ioniq(1), true, &known) {
            assert_ne!(
                &*p.label,
                format!("pilotes.hyundai.{}", p.key),
                "{language}: {}",
                p.key
            );
        }
    }
}

#[test]
fn the_older_cars_try_the_apps_orders_with_the_pin() {
    let s = Settings::default();
    let hazard = call_of(&Order::Hazard { horn: false }, &ioniq(0), &s, "dev").unwrap();
    assert!(hazard.path.ends_with("/ccs2/control/light") && hazard.control);
    assert_eq!(hazard.ccs2, 0, "the car's own protocol is declared");
    let valet = call_of(&Order::Valet(true), &ioniq(0), &s, "dev").unwrap();
    assert_eq!(valet.body.unwrap(), json!({"action": "activate"}));
    let port = call_of(&Order::Port(true), &ioniq(0), &s, "dev").unwrap();
    assert!(port.path.ends_with("/control/portdoor") && port.control);
}

#[test]
fn climate_at_max_is_the_warmest_with_every_heater() {
    let mut s = Settings::default();
    s.set("climate_minutes", &Value::Int(12));
    s.set("climate_seat_front_left", &Value::Text("heat_high".into()));
    let body = call_of(&Order::ClimateMax, &ioniq(0), &s, "dev")
        .unwrap()
        .body
        .unwrap();
    assert_eq!(body["tempCode"], "20H", "30 °C");
    assert_eq!(body["options"]["defrost"], true);
    assert_eq!(body["options"]["heating1"], 1);
    assert_eq!(body["options"]["wheelHeating"], 2);
    assert_eq!(body["options"]["igniOnDuration"], 12);
    assert_eq!(body["options"]["seatHeaterVentCMD"]["drvSeatOptCmd"], 8);
    assert_eq!(
        plan("climate_max", &Value::Text("start".into()), |_| None),
        Ok(Order::ClimateMax)
    );
}

#[test]
fn the_departures_are_read_from_the_car_and_sent_whole() {
    let state = json!({"Green": {"Reservation": {
        "Departure": {
            "Schedule1": {"Enable": 1, "Hour": 7, "Min": 30, "Mon": 1, "Tue": 1, "Wed": 0, "Thu": 1, "Fri": 1, "Sat": 0, "Sun": 0,
                          "Climate": {"Activation": 1, "Temperature": 21.5, "Defrost": 0}},
            "Schedule2": {"Enable": 0, "Hour": 31, "Min": 70}
        },
        "OffPeakTime": {"StartHour": 22, "StartMin": 0, "EndHour": 6, "EndMin": 0, "Mode": 3}
    }}});
    let plan = model::Schedule::from_state(&state).unwrap();
    assert!(plan.charging && plan.offpeak_only);
    assert_eq!(plan.departures[0].time, "07:30");
    assert_eq!(plan.departures[0].days, vec![1, 2, 4, 5]);
    assert!(plan.departures[0].climate);
    assert_eq!(plan.departures[1].time, "07:00", "31:70 is « not set »");
    assert!(model::Schedule::from_state(&json!({})).is_none());

    // What the page sends back, checked, then Hyundai's body.
    let sent = model::Schedule::parse(&plan.text()).unwrap();
    assert_eq!(sent, plan);
    let body = sent.payload();
    assert_eq!(
        body["reservChargeInfo1"]["reservInfo"]["time"],
        json!({"time": "0730", "timeSection": 0})
    );
    assert_eq!(
        body["reservChargeInfo1"]["reservInfo"]["day"],
        json!([1, 2, 4, 5])
    );
    assert_eq!(
        body["reservChargeInfo1"]["reservFatcSet"]["airTemp"]["value"],
        "21.5"
    );
    assert_eq!(
        body["offPeakPowerInfo"]["offPeakPowerTime1"]["starttime"],
        json!({"time": "1000", "timeSection": 1})
    );
    assert_eq!(
        body["offPeakPowerInfo"]["offPeakPowerTime1"]["endtime"],
        json!({"time": "0600", "timeSection": 0})
    );
    assert_eq!(body["offPeakPowerInfo"]["offPeakPowerFlag"], 2);
    assert_eq!(body["reservFlag"], 1);
    let call = call_of(
        &Order::Schedule(sent),
        &ioniq(0),
        &Settings::default(),
        "dev",
    )
    .unwrap();
    assert!(call.path.ends_with("/ccs2/reservation/chargehvac") && call.control);

    assert!(model::Schedule::parse(r#"{"charging":true}"#).is_err());
    let mut bad = plan.clone();
    bad.departures[0].time = "25:00".into();
    assert!(model::Schedule::parse(&bad.text()).is_err());
}

#[test]
fn the_driving_history_and_trips_read_into_values() {
    // The shapes of real answers (a 2022 IONIQ 5, kia_uvo #1031): period 0
    // sums the months listed, period 1 averages a day driven.
    let row = |period: i64, date: &str, wh: i64, km: f64| {
        json!({"drivingPeriod": period, "drivingDate": date, "totalPwrCsp": wh, "motorPwrCsp": wh * 3 / 4,
               "climatePwrCsp": wh / 5, "eDPwrCsp": wh / 20, "batteryMgPwrCsp": 0, "regenPwr": wh / 4, "calculativeOdo": km})
    };
    let all = json!({"resMsg": {
        "drivingInfo": [row(0, "", 283_603, 1530.0), row(1, "", 10_907, 58.846)],
        "drivingInfoDetail": [row(1, "202502", 41_595, 239.0), row(1, "202501", 242_008, 1291.0)]
    }});
    let days = json!({"resMsg": {
        "drivingInfo": [row(0, "", 283_603, 1530.0), row(1, "", 10_907, 58.846), row(2, "", 16_140, 100.0)],
        "drivingInfoDetail": [row(0, "20250205", 16_140, 100.0), row(0, "20250204", 13_642, 78.0)]
    }});
    let r: HashMap<_, _> = model::driving(&all, &days).into_iter().collect();
    let read = |k: &str| -> Json {
        let Value::Text(text) = &r[k] else {
            panic!("{k}")
        };
        serde_json::from_str(text).unwrap()
    };
    let summary = read("driving_summary");
    assert_eq!(summary["total"]["kwh"], 283.6);
    assert_eq!(summary["total"]["km"], 1530.0);
    assert_eq!(summary["total"]["regen_kwh"], 70.9);
    assert_eq!(summary["average_day"]["km"], 58.8);
    assert_eq!(
        (summary["from"].as_str(), summary["to"].as_str()),
        (Some("2025-01"), Some("2025-02"))
    );
    let months = read("driving_months");
    assert_eq!(months[0]["month"], "2025-01", "oldest first");
    assert_eq!(months[1]["electronics_kwh"], 2.1);
    let d = read("driving_days");
    assert_eq!(d[0]["date"], "2025-02-04");
    assert_eq!(d[1]["kwh"], 16.1);
    assert_eq!(d[1]["motor_kwh"], 12.1);
    assert_eq!(d[1]["battery_care_kwh"], 0.0);
    assert!(!r.contains_key("consumption_30d"));

    let month = json!({"resMsg": {"tripDist": 640, "tripDrvTime": 720, "tripIdleTime": 30, "tripAvgSpeed": 48, "tripMaxSpeed": 128,
        "monthTripDayCnt": 1, "tripDayList": [{"tripDayInMonth": "20261127", "tripCntDay": 2}]}});
    let Some(Value::Text(text)) = model::trips_month(&month, "202611") else {
        panic!()
    };
    let m: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (
            m["month"].as_str(),
            m["km"].as_f64(),
            m["idle_min"].as_f64()
        ),
        (Some("2026-11"), Some(640.0), Some(30.0))
    );
    assert_eq!(m["days"][0]["trips"], 2.0);

    let day = json!({"resMsg": {"dayTripList": [{"tripDist": 38, "tripDrvTime": 43, "tripIdleTime": 4, "tripAvgSpeed": 52, "tripMaxSpeed": 116,
        "tripList": [{"tripTime": "153200", "tripDist": 17, "tripDrvTime": 21, "tripIdleTime": 2, "tripAvgSpeed": 57, "tripMaxSpeed": 105},
                     {"tripTime": "233000", "tripDist": 21, "tripDrvTime": 40, "tripIdleTime": 2, "tripAvgSpeed": 66, "tripMaxSpeed": 116}]}]}});
    let Some(Value::Text(text)) = model::trips_day(&day, "2026-11-28") else {
        panic!()
    };
    let d: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(d["date"], "2026-11-28");
    assert_eq!(d["day"]["km"], 38.0);
    assert_eq!(
        (
            d["trips"][0]["time"].as_str(),
            d["trips"][0]["end"].as_str()
        ),
        (Some("15:32"), Some("15:55"))
    );
    assert_eq!(d["trips"][1]["end"], "00:12", "past midnight");
    let Some(Value::Text(empty)) =
        model::trips_day(&json!({"resMsg": {"dayTripList": []}}), "2026-11-28")
    else {
        panic!()
    };
    assert_eq!(
        serde_json::from_str::<Json>(&empty).unwrap()["trips"],
        json!([])
    );
}

#[test]
fn a_day_is_asked_as_hyundai_takes_it() {
    let none = |_: &str| None;
    assert_eq!(
        plan("trips_day", &Value::Text("2026-11-27".into()), none),
        Ok(Order::TripsDay("20261127".into()))
    );
    assert!(plan("trips_day", &Value::Text("2026-02-30".into()), none).is_err());
    assert!(plan("trips_day", &Value::Text("hier".into()), none).is_err());
}
