<p align="center">
  <img src=".github/assets/banner.jpg" alt="acs-api-rs" width="100%">
</p>

<p align="center">
  <a href="https://github.com/interpretica-io/acs-api-rs/actions/workflows/ci.yml"><img src="https://github.com/interpretica-io/acs-api-rs/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/interpretica-io/acs-api-rs/releases/latest"><img src="https://img.shields.io/github/v/release/interpretica-io/acs-api-rs?sort=semver&display_name=tag" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/rust-2021-orange?logo=rust" alt="Rust 2021">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/interpretica-io/acs-api-rs" alt="License"></a>
</p>

acs-api-rs talks to the [GenieACS](https://genieacs.com) northbound API
(NBI) so a Rust program can manage TR-069 devices without writing the HTTP
calls by hand. It uses blocking `reqwest` with rustls, so you don't need
Tokio or OpenSSL. GenieACS is the only ACS it supports for now; `AcsType`
has room for others.

## Add it to your project

The crate isn't on crates.io. Pin a release tag from git:

```toml
[dependencies]
acs-api-rs = { git = "https://github.com/interpretica-io/acs-api-rs.git", tag = "0.2.31" }
```

## Example

```rust
use acs_api_rs::acs_type::AcsType;
use acs_api_rs::connection::AcsConnection;
use acs_api_rs::parameter_value::ParameterValue;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let conn = AcsConnection::new(AcsType::GenieAcs, "http://genieacs:7557".into());

    for dev in conn.list_devices()? {
        println!("{} last inform {}", dev.id, dev.last_inform);
    }

    let id = "A0B1C2-Router-SN0001".to_string();
    let tree = conn.get_parameter_values(id.clone(), vec!["Device.DeviceInfo".into()])?;
    if let Some(info) = tree.get_subnode("Device").and_then(|d| d.get_subnode("DeviceInfo")) {
        println!("{} parameters under DeviceInfo", info.subnodes.len());
    }

    conn.set_parameter_values(
        id.clone(),
        vec![ParameterValue::new("Device.WiFi.SSID.1.SSID", "office", "xsd:string")],
    )?;
    conn.reboot(id)?;
    Ok(())
}
```

`get_parameter_values` returns a `DataNode` tree whose root has a single
`Device` child. Each node carries its value, type, `writable` flag and
children. If you also want
the time GenieACS last heard each parameter, call `get_parameter_values_ts`.
It returns the same tree plus a map from full path to a millisecond timestamp,
which lets you tell a parameter the device still reports from a stale one
GenieACS kept.

## What `AcsConnection` covers

| Area    | Methods                                                                                |
| ------- | -------------------------------------------------------------------------------------- |
| Devices | `list_devices`, `del_device`, `add_del_tag`                                            |
| Data    | `get_parameter_values`, `get_parameter_values_ts`, `set_parameter_values`, `refresh_object`, `add_del_object` |
| Actions | `reboot`, `factory_reset`, `download`                                                  |
| Files   | `upload_file`, `delete_file`                                                           |
| Tasks   | `list_tasks`, `delete_task`                                                            |

Calls that create a task ask GenieACS to send a connection request, so the
device picks the task up right away if it's reachable. Every method returns
`Result<_, Box<dyn Error>>`; an HTTP status outside 2xx comes back as an error
with the status in the message.

To see the raw requests and responses on stderr, set `debug_log`,
`list_debug_log`, `get_debug_log` or `parse_debug_log` on the connection.

## Releases

Bump `version` in `Cargo.toml` and push to `main`. CI runs fmt, clippy and the
tests on Linux, macOS and Windows; if they pass and no release exists for that
version, it tags the commit and publishes a GitHub release.

## License

[MIT](LICENSE)
