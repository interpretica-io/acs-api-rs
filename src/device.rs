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

/// A fault the ACS recorded for a device: an RPC the device answered with a
/// CWMP fault, or one the ACS could not complete. While its task is still
/// listed, the ACS runs that task again at the device's next session.
#[derive(Serialize, Deserialize, PartialEq, Clone, Debug)]
pub struct AcsFault {
    /// GenieACS: "<device id>:<channel>".
    #[serde(default = "unset_str", rename = "_id")]
    pub id: String,

    #[serde(default = "unset_str")]
    pub device: String,

    /// What faulted: "task_<task id>" for a task, otherwise a provision or
    /// preset channel.
    #[serde(default = "unset_str")]
    pub channel: String,

    /// E.g. "cwmp.9003".
    #[serde(default = "unset_str")]
    pub code: String,

    #[serde(default = "unset_str")]
    pub message: String,

    #[serde(default = "unset_str")]
    pub timestamp: String,

    /// How many times the ACS has run it again since it first faulted.
    #[serde(default)]
    pub retries: u64,
}

impl AcsFault {
    /// The id of the task that faulted, when it was a task.
    pub fn task_id(&self) -> Option<&str> {
        self.channel.strip_prefix("task_")
    }
}

/// What the ACS did with a task it was handed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSubmission {
    /// The task's id on the ACS; empty when the ACS did not say.
    pub task_id: String,
    /// The device ran the task in the session the request started. False
    /// when it is still queued - the device did not answer in time - or
    /// faulted; either way it is still listed, and the ACS runs it at the
    /// device's next session unless it is deleted.
    pub completed: bool,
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

    /// Verbatim shape of a GenieACS fault of a setParameterValues task.
    const REAL_FAULT: &str = r#"[{
        "_id": "000000-Generic-SERIAL1:task_6b1fc6dd94544e60784fc7bc",
        "device": "000000-Generic-SERIAL1",
        "channel": "task_6b1fc6dd94544e60784fc7bc",
        "timestamp": "2026-12-14T10:37:34.296Z",
        "code": "cwmp.9003",
        "message": "Invalid arguments",
        "detail": {"faultCode": "9003", "faultString": "Invalid arguments"},
        "retries": 0,
        "provisions": "[]"
    }, {
        "_id": "000000-Generic-SERIAL1:default",
        "channel": "default",
        "code": "script.Error"
    }]"#;

    #[test]
    fn decodes_faults_and_finds_their_tasks() {
        let faults: Vec<AcsFault> = serde_json::from_str(REAL_FAULT).expect("must decode");
        assert_eq!(faults.len(), 2);
        assert_eq!(faults[0].code, "cwmp.9003");
        assert_eq!(faults[0].retries, 0);
        assert_eq!(faults[0].task_id(), Some("6b1fc6dd94544e60784fc7bc"));
        assert_eq!(faults[1].task_id(), None, "a provision fault has no task");
    }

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
