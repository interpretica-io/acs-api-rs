use crate::acs_type::*;
use crate::data_node::*;
use crate::device::*;
use crate::parameter_value::*;
use crate::request::add_delete_object::*;
use crate::request::download_command::*;
use crate::request::refresh_object::*;
use crate::request::set_parameter_values::*;
use crate::request::simple_command::*;
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use urlencoding::encode;

pub struct AcsConnection {
    pub addr: String,
    pub acs_type: AcsType,
    pub debug_log: bool,
    pub list_debug_log: bool,
    pub get_debug_log: bool,
    pub parse_debug_log: bool,
    client: Client,
}

impl AcsConnection {
    pub fn new(acs_type: AcsType, addr: String) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(10)
            .build()
            .expect("Failed to build HTTP client");

        return Self {
            acs_type,
            addr,
            debug_log: false,
            list_debug_log: false,
            get_debug_log: false,
            parse_debug_log: false,
            client,
        };
    }

    fn encode_device(&self, device_id: &str) -> String {
        return encode(device_id).to_string();
    }

    pub fn list_devices(&self) -> Result<Vec<AcsDevice>, Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!("{}/devices", self.addr);

        if self.list_debug_log {
            eprintln!("[list_devices] URL: {}", url);
        }

        // Send a GET request
        let response = self.client.get(&url).send()?;

        if self.list_debug_log {
            eprintln!("[list_devices] Status: {:?}", response.status());
        }

        // Check if the request was successful
        if response.status().is_success() {
            // Parse the JSON response
            let s = response.text()?.clone();
            if self.list_debug_log {
                eprintln!("[list_devices] Response body: {}", s);
            }
            let val: Vec<AcsDevice> = serde_json::from_str(&s)?;
            return Ok(val);
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn set_parameter_values(
        &self,
        device_id: String,
        parameter_values: Vec<ParameterValue>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices/{}/tasks?connection_request",
            self.addr,
            self.encode_device(&device_id)
        );

        if self.debug_log {
            eprintln!("[set_parameter_values] URL: {}", url);
        }
        let req = SetParameterValues::new(parameter_values.clone());
        if self.debug_log {
            eprintln!(
                "[set_parameter_values] Request: {}",
                serde_json::to_string(&req).unwrap()
            );
        }

        // Send a POST request
        let response = self.client.post(&url).json(&req).send();

        match response {
            Ok(ref _resp) => {}
            Err(err) => {
                if self.debug_log {
                    eprintln!(
                        "[set_parameter_values] HTTP error while sending request: {:?}",
                        err
                    );
                }
                return Err(Box::from(err));
            }
        };

        let response = response.unwrap();
        if self.debug_log {
            eprintln!("[set_parameter_values] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    /// GenieACS writes "_timestamp" as an ISO-8601 string, and occasionally as
    /// epoch milliseconds. Only the ordering of these values is ever used, so
    /// anything unparseable is simply absent rather than defaulted to a number
    /// that would sort.
    fn parse_timestamp(v: &Value) -> Option<i64> {
        match v {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => {
                // "2026-08-26T01:57:41.714Z" -> epoch millis, without pulling
                // in a date crate for a field that is only ever compared.
                let b = s.as_bytes();
                if b.len() < 19 {
                    return None;
                }
                let num = |a: usize, z: usize| -> Option<i64> {
                    s.get(a..z).and_then(|x| x.parse::<i64>().ok())
                };
                let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
                let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
                let ms = if b.len() >= 23 && b[19] == b'.' {
                    num(20, 23).unwrap_or(0)
                } else {
                    0
                };
                // Days since the epoch by Howard Hinnant's civil_from_days.
                let y2 = if mo <= 2 { y - 1 } else { y };
                let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
                let yoe = y2 - era * 400;
                let mp = (mo + 9) % 12;
                let doy = (153 * mp + 2) / 5 + d - 1;
                let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
                let days = era * 146097 + doe - 719468;
                Some(((days * 86400 + h * 3600 + mi * 60 + sec) * 1000) + ms)
            }
            _ => None,
        }
    }

    /// Walk the GenieACS device document into a DataNode, collecting the
    /// "_timestamp" it puts on every node, keyed by full parameter path.
    ///
    /// It cannot travel in the DataNode itself: that type is serialised into
    /// the caller's database and is built as a struct literal in a dozen
    /// places, so a new field would change stored documents everywhere. A map
    /// alongside costs one allocation and leaves both alone.
    fn parse_device_tree_ts(
        &self,
        json: &Value,
        prefix: &str,
        ts: &mut Option<&mut HashMap<String, i64>>,
    ) -> DataNode {
        let mut root = DataNode::new();

        if self.parse_debug_log {
            eprintln!("[parse_device_tree] Parsing node: {}", json);
        }

        if let Some(obj) = json.as_object() {
            for (key, value) in obj {
                // GenieACS decorates every container with its own metadata keys
                // ("_object", "_timestamp", "_writable", ...) next to the real
                // children. Leaf metadata ("_value"/"_type"/"_writable") is read
                // from the parent below, so nothing underscore-prefixed ever
                // belongs in the tree as a node of its own -- otherwise callers
                // enumerating a container's keys mistake the metadata for
                // object instances.
                if key.starts_with('_') {
                    if self.parse_debug_log {
                        eprintln!("[parse_device_tree] Skipping metadata key: {}", key);
                    }
                    continue;
                }

                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{}.{}", prefix, key)
                };
                if let Some(map) = ts.as_deref_mut() {
                    if let Some(t) = value.get("_timestamp").and_then(Self::parse_timestamp) {
                        map.insert(path.clone(), t);
                    }
                }

                if self.parse_debug_log {
                    eprintln!("[parse_device_tree] Processing key: {}", key);
                }
                let mut child_node = DataNode::new();

                if let Some(sub_obj) = value.as_object() {
                    if sub_obj.contains_key("_value") && sub_obj.contains_key("_type") {
                        child_node.value = match &sub_obj["_value"] {
                            Value::Bool(b) => b.to_string(),
                            Value::String(s) => s.clone(),
                            Value::Number(n) => n.to_string(),
                            _ => "".to_string(),
                        };
                        child_node.value_type = sub_obj["_type"]
                            .as_str()
                            .map(String::from)
                            .unwrap_or("".to_string());
                        if self.parse_debug_log {
                            eprintln!(
                                "[parse_device_tree] key={} value={} type={} writable={:?}",
                                key,
                                child_node.value,
                                child_node.value_type,
                                sub_obj.get("_writable")
                            );
                        }
                        if sub_obj.contains_key("_writable") {
                            child_node.writable = sub_obj
                                .get("_writable")
                                .and_then(|w| w.as_bool())
                                .unwrap_or(false);
                        } else {
                            /* Should it be considered writable? */
                            child_node.writable = false;
                        }
                    } else {
                        child_node = self.parse_device_tree_ts(value, &path, ts);
                    }
                }

                root.subnodes.insert(key.clone(), child_node);
            }
        }

        root
    }

    pub fn get_parameter_values(
        &self,
        device_id: String,
        parameter_names: Vec<String>,
    ) -> Result<DataNode, Box<dyn std::error::Error>> {
        self.get_parameter_values_ts(device_id, parameter_names)
            .map(|(node, _)| node)
    }

    /// The tree, plus what GenieACS says about when each node was last heard
    /// from, keyed by full parameter path ("Device.WiFi.SSID.1.SSID").
    ///
    /// Same single request as get_parameter_values - the timestamps are in the
    /// response either way and were simply being discarded. Callers use them to
    /// tell a node the device still reports from one it has stopped reporting:
    /// GenieACS keeps the latter until something deletes it.
    pub fn get_parameter_values_ts(
        &self,
        device_id: String,
        parameter_names: Vec<String>,
    ) -> Result<(DataNode, HashMap<String, i64>), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices?query=%7B%22_id%22%3A%22{}%22%7D&projection={}",
            self.addr,
            self.encode_device(&device_id),
            parameter_names.join(",")
        );

        if self.get_debug_log {
            eprintln!("[get_parameter_values] URL: {}", url);
            eprintln!("[get_parameter_values] device_id: {}", device_id);
            eprintln!("[get_parameter_values] parameters: {:?}", parameter_names);
        }

        // Send a GET request
        let response = self.client.get(&url).send()?;

        if self.get_debug_log {
            eprintln!("[get_parameter_values] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            let s = response.text()?.clone();
            if self.get_debug_log {
                eprintln!("[get_parameter_values] Response body: {}", s);
            }
            let json: Value = serde_json::from_str(&s)?;
            let root_device_array = json.as_array().unwrap();
            if !root_device_array.is_empty() {
                let root_device = &root_device_array[0].clone();
                if let Some(root_device_obj) = root_device.as_object() {
                    if root_device_obj.contains_key("Device") {
                        let device_node = &root_device_obj["Device"].clone();
                        let mut stamps: HashMap<String, i64> = HashMap::new();
                        let device_node = self.parse_device_tree_ts(
                            device_node,
                            "Device",
                            &mut Some(&mut stamps),
                        );
                        let mut root_node = DataNode {
                            value: "".to_string(),
                            value_type: "".to_string(),
                            writable: false,
                            subnodes: HashMap::new(),
                        };
                        root_node.subnodes.insert("Device".to_string(), device_node);
                        return Ok((root_node, stamps));
                    }
                }
            }

            return Err(Box::from("Bad response"));
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn refresh_object(
        &self,
        device_id: String,
        object: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices/{}/tasks?connection_request",
            self.addr,
            self.encode_device(&device_id)
        );

        let req = RefreshObject::new(object);

        if self.debug_log {
            eprintln!("[refresh_object] URL: {}", url);
            eprintln!(
                "[refresh_object] Request: {}",
                serde_json::to_string(&req).unwrap()
            );
        }

        // Send a POST request
        let response = self.client.post(&url).json(&req).send()?;

        if self.debug_log {
            eprintln!("[refresh_object] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn reboot(&self, device_id: String) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices/{}/tasks?connection_request",
            self.addr,
            self.encode_device(&device_id)
        );

        let req = SimpleCommand::new("reboot");

        if self.debug_log {
            eprintln!("[reboot] URL: {}", url);
            eprintln!("[reboot] Request: {}", serde_json::to_string(&req).unwrap());
        }

        // Send a POST request
        let response = self.client.post(&url).json(&req).send()?;

        if self.debug_log {
            eprintln!("[reboot] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn factory_reset(&self, device_id: String) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices/{}/tasks?connection_request",
            self.addr,
            self.encode_device(&device_id)
        );

        let req = SimpleCommand::new("factoryReset");

        if self.debug_log {
            eprintln!("[factory_reset] URL: {}", url);
            eprintln!(
                "[factory_reset] Request: {}",
                serde_json::to_string(&req).unwrap()
            );
        }

        // Send a POST request
        let response = self.client.post(&url).json(&req).send()?;

        if self.debug_log {
            eprintln!("[factory_reset] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn add_del_object(
        &self,
        device_id: String,
        add: bool,
        object_name: String,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices/{}/tasks?connection_request",
            self.addr,
            self.encode_device(&device_id)
        );

        if self.debug_log {
            eprintln!("[add_del_object] URL: {}", url);
        }
        let req = AddDeleteObject::new(add, &object_name);
        if self.debug_log {
            eprintln!(
                "[add_del_object] Request: {}",
                serde_json::to_string(&req).unwrap()
            );
        }

        // Send a POST request
        let response = self.client.post(&url).json(&req).send();
        match response {
            Ok(ref _resp) => {}
            Err(err) => {
                if self.debug_log {
                    eprintln!(
                        "[add_del_object] HTTP error while sending request: {:?}",
                        err
                    );
                }
                return Err(Box::from(err));
            }
        };

        let response = response.unwrap();
        if self.debug_log {
            eprintln!("[add_del_object] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn del_device(&self, device_id: String) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!("{}/devices/{}", self.addr, self.encode_device(&device_id));

        if self.debug_log {
            eprintln!("[del_device] URL: {}", url);
        }

        // Send a DELETE request
        let response = self.client.delete(&url).send()?;

        if self.debug_log {
            eprintln!("[del_device] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn add_del_tag(
        &self,
        device_id: String,
        add: bool,
        tag: String,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices/{}/tags/{}",
            self.addr,
            self.encode_device(&device_id),
            tag
        );

        if self.debug_log {
            eprintln!("[add_del_tag] URL: {}", url);
            eprintln!("[add_del_tag] add={} tag={}", add, tag);
        }

        // Send a POST/DELETE request
        let response = if add {
            self.client.post(&url).send()?
        } else {
            self.client.delete(&url).send()?
        };

        if self.debug_log {
            eprintln!("[add_del_tag] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn upload_file(
        &self,
        name: &str,
        path: &str,
        file_type: &str,
        oui: &str,
        product_class: &str,
        version: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!("{}/files/{}", self.addr, name);

        // Create set of headers
        let mut headers = HeaderMap::new();
        headers.insert("fileType", HeaderValue::from_str(file_type)?);
        headers.insert("oui", HeaderValue::from_str(oui)?);
        headers.insert("productClass", HeaderValue::from_str(product_class)?);
        headers.insert("version", HeaderValue::from_str(version)?);

        // Read file
        let file_bytes = std::fs::read(path)?;

        if self.debug_log {
            eprintln!("[upload_file] URL: {}", url);
            eprintln!("[upload_file] File bytes: {:?}", file_bytes.len());
        }
        // Send request
        let response = self
            .client
            .put(&url)
            .headers(headers)
            .body(file_bytes)
            .send()?;
        if self.debug_log {
            eprintln!("[upload_file] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn delete_file(&self, name: &str) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!("{}/files/{}", self.addr, name);

        if self.debug_log {
            eprintln!("[delete_file] URL: {}", url);
        }

        // Send request
        let response = self.client.delete(&url).send()?;

        if self.debug_log {
            eprintln!("[delete_file] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn download(
        &self,
        device_id: String,
        filename: String,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        // Define the URL
        let url = format!(
            "{}/devices/{}/tasks?connection_request",
            self.addr,
            self.encode_device(&device_id)
        );

        let req = DownloadCommand::new(&filename);

        if self.debug_log {
            eprintln!("[download] URL: {}", url);
            eprintln!(
                "[download] Request: {}",
                serde_json::to_string(&req).unwrap()
            );
        }

        // Send a POST request
        let response = self.client.post(&url).json(&req).send()?;
        if self.debug_log {
            eprintln!("[download] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }

    pub fn list_tasks(&self, device_id: &str) -> Result<Vec<AcsTask>, Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        let url = format!(
            "{}/tasks?query={{\"device\":\"{}\"}}",
            self.addr,
            self.encode_device(device_id)
        );

        if self.debug_log {
            eprintln!("[list_tasks] URL: {}", url);
        }

        let response = self.client.get(&url).send()?;

        if self.debug_log {
            eprintln!("[list_tasks] Status: {:?}", response.status());
        }

        if !response.status().is_success() {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }

        let tasks: Vec<AcsTask> = response.json()?;

        if self.debug_log {
            eprintln!("[list_tasks] Got {} task(s)", tasks.len());
        }

        Ok(tasks)
    }

    pub fn delete_task(&self, task_id: &str) -> Result<(), Box<dyn std::error::Error>> {
        if !matches!(self.acs_type, AcsType::GenieAcs) {
            return Err(Box::from("Unknown ACS type"));
        }

        let url = format!("{}/tasks/{}", self.addr, task_id);

        if self.debug_log {
            eprintln!("[delete_task] URL: {}", url);
        }

        let response = self.client.delete(&url).send()?;

        if self.debug_log {
            eprintln!("[delete_task] Status: {:?}", response.status());
        }

        if response.status().is_success() {
            return Ok(());
        } else {
            return Err(Box::from(format!(
                "Response indicates failure: {}",
                response.status()
            )));
        }
    }
}

#[cfg(test)]
mod parse_device_tree_tests {
    use super::*;

    /// Shape of a real GenieACS projection: containers carry "_object",
    /// "_timestamp" and "_writable" alongside their actual children.
    const REAL_PROJECTION: &str = r#"{
        "_object": true,
        "_timestamp": "2026-08-17T10:00:00.000Z",
        "_writable": false,
        "WiFi": {
            "_object": true,
            "_timestamp": "2026-08-17T10:00:00.000Z",
            "SSID": {
                "_object": true,
                "_writable": true,
                "1": {
                    "_object": true,
                    "_timestamp": "2026-08-17T10:00:00.000Z",
                    "SSID": {
                        "_value": "wlan-24",
                        "_type": "xsd:string",
                        "_timestamp": "2026-08-17T10:00:00.000Z",
                        "_writable": true
                    }
                }
            },
            "AccessPoint": {
                "_object": true,
                "_timestamp": "2026-08-17T10:00:00.000Z",
                "1": {
                    "_object": true,
                    "AssociatedDevice": {
                        "_object": true,
                        "_timestamp": "2026-08-17T10:00:00.000Z",
                        "_writable": false,
                        "1": {
                            "_object": true,
                            "MACAddress": {
                                "_value": "92:68:AB:CD:EF:01",
                                "_type": "xsd:string",
                                "_writable": false
                            }
                        }
                    }
                }
            }
        }
    }"#;

    fn conn() -> AcsConnection {
        AcsConnection::new(AcsType::GenieAcs, "http://localhost".to_string())
    }

    #[test]
    fn metadata_keys_do_not_become_nodes() {
        let json: Value = serde_json::from_str(REAL_PROJECTION).expect("must decode");
        let tree = conn().parse_device_tree_ts(&json, "", &mut None);

        for meta in ["_object", "_timestamp", "_writable"] {
            assert!(tree.get_subnode(meta).is_none(), "root kept {}", meta);
        }

        let assoc = tree
            .get_subnode("WiFi")
            .and_then(|n| n.get_subnode("AccessPoint"))
            .and_then(|n| n.get_subnode("1"))
            .and_then(|n| n.get_subnode("AssociatedDevice"))
            .expect("instance container must be present");

        // Only the instance is left: callers enumerating the keys of a container
        // must not see its metadata siblings as instances of their own.
        let keys: Vec<&String> = assoc.subnodes.keys().collect();
        assert_eq!(keys, vec!["1"]);
    }

    /// The whole point of the map: a caller must be able to ask "when was THIS
    /// node last heard from" by the same path it addresses the node with.
    #[test]
    fn collects_timestamps_by_full_path() {
        let json: Value = serde_json::from_str(REAL_PROJECTION).expect("must decode");
        let mut stamps: HashMap<String, i64> = HashMap::new();
        let _ = conn().parse_device_tree_ts(&json, "Device", &mut Some(&mut stamps));

        assert!(!stamps.is_empty(), "no timestamps collected at all");
        assert!(
            stamps.keys().all(|k| k.starts_with("Device.")),
            "paths must be rooted at the prefix given"
        );
        assert!(
            stamps.keys().any(|k| k.contains("WiFi.SSID")),
            "expected a nested path, got: {:?}",
            stamps.keys().take(5).collect::<Vec<_>>()
        );
    }

    #[test]
    fn leaf_values_are_still_parsed() {
        let json: Value = serde_json::from_str(REAL_PROJECTION).expect("must decode");
        let tree = conn().parse_device_tree_ts(&json, "", &mut None);

        let ssid = tree
            .get_subnode("WiFi")
            .and_then(|n| n.get_subnode("SSID"))
            .and_then(|n| n.get_subnode("1"))
            .and_then(|n| n.get_subnode("SSID"))
            .expect("SSID leaf must be present");

        assert_eq!(ssid.value, "wlan-24");
        assert_eq!(ssid.value_type, "xsd:string");
        assert!(ssid.writable);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The date arithmetic is hand-rolled, so it is worth pinning: only the
    /// ORDERING of these values is used, and an off-by-one era or leap rule
    /// would still produce plausible-looking numbers that sort wrongly across
    /// a month or year boundary.
    fn ts(s: &str) -> i64 {
        AcsConnection::parse_timestamp(&Value::String(s.to_string())).unwrap()
    }

    #[test]
    fn parses_iso_timestamps_against_known_epochs() {
        assert_eq!(ts("1970-01-01T00:00:00.000Z"), 0);
        assert_eq!(ts("2000-01-01T00:00:00.000Z"), 946_684_800_000);
        assert_eq!(ts("2026-08-26T01:57:41.714Z"), 1_787_709_461_714);
        // Without a fractional part.
        assert_eq!(ts("2026-08-26T01:57:41Z"), 1_787_709_461_000);
    }

    #[test]
    fn orders_across_leap_days_and_boundaries() {
        assert!(ts("2024-02-28T23:59:59.000Z") < ts("2024-02-29T00:00:00.000Z"));
        assert!(ts("2024-02-29T00:00:00.000Z") < ts("2024-03-01T00:00:00.000Z"));
        // 1900 is not a leap year, 2000 is - the rule the era arithmetic exists for.
        assert_eq!(
            ts("2000-03-01T00:00:00.000Z") - ts("2000-02-28T00:00:00.000Z"),
            2 * 86_400_000
        );
        assert!(ts("2026-12-31T23:59:59.999Z") < ts("2027-01-01T00:00:00.000Z"));
    }

    #[test]
    fn accepts_epoch_millis_and_rejects_junk() {
        assert_eq!(
            AcsConnection::parse_timestamp(&Value::Number(1_787_709_461_714i64.into())),
            Some(1_787_709_461_714)
        );
        assert_eq!(
            AcsConnection::parse_timestamp(&Value::String("".into())),
            None
        );
        assert_eq!(
            AcsConnection::parse_timestamp(&Value::String("not a date".into())),
            None
        );
        assert_eq!(AcsConnection::parse_timestamp(&Value::Bool(true)), None);
    }
}
