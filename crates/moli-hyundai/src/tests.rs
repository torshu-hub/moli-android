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
    ] {
        assert!(k.contains(key), "{key}");
    }
    for key in [
        "hazard",
        "windows",
        "valet",
        "charging_current",
        "latitude",
        "fuel_level",
    ] {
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
