use crate::util::accessor::*;
use serde::{Deserialize, Serialize};

fn unset_vec_vec_str() -> Vec<Vec<String>> {
    Vec::new()
}

/// Render one element of a task's parameter tuple as text.
fn json_scalar_to_string(v: serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s,
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Deserialize `parameterValues` leniently.
///
/// GenieACS stores a setParameterValues task's entries as `[name, value]` or
/// `[name, value, type]`, and `value` keeps whatever JSON type it was queued
/// with: a VLAN id comes back as the number `2`, a switch as `true`. Decoding
/// straight into `Vec<Vec<String>>` therefore failed on any task carrying a
/// non-string value, and serde's error aborted the entire response — so
/// `list_tasks` returned Err and the caller's pre-apply task cleanup silently
/// never ran, letting stale tasks pile up for months. Accept any scalar and
/// render it as text; the tuple arity is left as sent.
fn de_parameter_values<'de, D>(deserializer: D) -> Result<Vec<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = <Vec<Vec<serde_json::Value>> as Deserialize>::deserialize(deserializer)?;
    Ok(raw
        .into_iter()
        .map(|entry| entry.into_iter().map(json_scalar_to_string).collect())
        .collect())
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
#[repr(C)]
pub struct AcsDeviceId {
    #[serde(default = "unset_str", rename = "_Manufacturer")]
    pub manufacturer: String,
    #[serde(default = "unset_str", rename = "_OUI")]
    pub oui: String,
    #[serde(default = "unset_str", rename = "_ProductClass")]
    pub product_class: String,
    #[serde(default = "unset_str", rename = "_SerialNumber")]
    pub serial_number: String,
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
#[repr(C)]
pub struct AcsTask {
    #[serde(default = "unset_str", rename = "_id")]
    pub id: String,

    #[serde(default = "unset_str")]
    pub device: String,

    #[serde(default = "unset_str")]
    pub name: String,

    #[serde(default = "unset_str")]
    pub timestamp: String,

    /// Populated for addObject / deleteObject tasks
    #[serde(default = "unset_str", rename = "objectName")]
    pub object_name: String,

    /// Populated for setParameterValues tasks: [[param, value], ...]
    #[serde(
        default = "unset_vec_vec_str",
        rename = "parameterValues",
        deserialize_with = "de_parameter_values"
    )]
    pub parameter_values: Vec<Vec<String>>,
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
#[repr(C)]
pub struct AcsDevice {
    #[serde(default = "unset_str", rename = "_id")]
    pub id: String,
    #[serde(default = "unset_acs_device_id", rename = "_deviceId")]
    pub device_id: AcsDeviceId,

    #[serde(default = "unset_str", rename = "_lastInform")]
    pub last_inform: String,

    #[serde(default = "unset_str", rename = "_registered")]
    pub registered: String,

    /// When the device last reported a "1 BOOT" event: it was powered on or
    /// rebooted. Empty when the ACS has never seen one.
    #[serde(default = "unset_str", rename = "_lastBoot")]
    pub last_boot: String,

    /// When the device last reported a "0 BOOTSTRAP" event: its first contact
    /// with this ACS, or the first after a factory reset or a reflash that
    /// cleared its CWMP state. Empty when the ACS has never seen one.
    #[serde(default = "unset_str", rename = "_lastBootstrap")]
    pub last_bootstrap: String,
}

#[cfg(test)]
mod task_decoding_tests {
    use super::*;

    /// Verbatim shape of a real GenieACS task, including the numeric channel
    /// that used to abort decoding of the whole list.
    const REAL_TASK: &str = r#"[{
        "_id": "6a70bcd119fba5c24fb7df40",
        "name": "setParameterValues",
        "device": "8C1F64EC-Generic-V0000%2D0002",
        "parameterValues": [
            ["Device.WiFi.SSID.1.SSID", "ssid24ghz"],
            ["Device.WiFi.Radio.1.Channel", 2],
            ["Device.WiFi.AccessPoint.1.Enable", true],
            ["Device.WiFi.SSID.2.SSID", "ssid5ghz", "xsd:string"]
        ]
    }]"#;

    #[test]
    fn decodes_tasks_with_non_string_parameter_values() {
        let tasks: Vec<AcsTask> = serde_json::from_str(REAL_TASK).expect("must decode");
        assert_eq!(tasks.len(), 1);
        let t = &tasks[0];
        assert_eq!(t.id, "6a70bcd119fba5c24fb7df40");
        assert_eq!(t.name, "setParameterValues");
        assert_eq!(
            t.parameter_values[0],
            vec!["Device.WiFi.SSID.1.SSID", "ssid24ghz"]
        );
        // The number and the boolean survive as their textual form.
        assert_eq!(
            t.parameter_values[1],
            vec!["Device.WiFi.Radio.1.Channel", "2"]
        );
        assert_eq!(
            t.parameter_values[2],
            vec!["Device.WiFi.AccessPoint.1.Enable", "true"]
        );
        // A three-element tuple keeps its type element.
        assert_eq!(t.parameter_values[3].len(), 3);
        assert_eq!(t.parameter_values[3][2], "xsd:string");
    }

    #[test]
    fn decodes_tasks_without_parameter_values() {
        // addObject / refreshObject tasks carry no parameterValues at all.
        let tasks: Vec<AcsTask> = serde_json::from_str(
            r#"[{"_id":"abc","name":"addObject","objectName":"Device.WiFi.SSID"}]"#,
        )
        .expect("must decode");
        assert!(tasks[0].parameter_values.is_empty());
        assert_eq!(tasks[0].object_name, "Device.WiFi.SSID");
    }

    #[test]
    fn a_device_carries_its_last_boot_and_bootstrap() {
        let d: Vec<AcsDevice> = serde_json::from_str(
            r#"[{"_id": "OUI-Class-SN1",
                 "_lastInform": "2026-12-02T20:15:30.521Z",
                 "_lastBoot": "2026-12-02T19:58:06.693Z",
                 "_lastBootstrap": "2026-12-02T19:58:06.693Z",
                 "_registered": "2026-10-29T09:50:32.904Z"},
                {"_id": "OUI-Class-SN2"}]"#,
        )
        .unwrap();
        assert_eq!(d[0].last_boot, "2026-12-02T19:58:06.693Z");
        assert_eq!(d[0].last_bootstrap, "2026-12-02T19:58:06.693Z");
        assert_eq!(d[1].last_bootstrap, "", "absent when never seen");
    }
}
