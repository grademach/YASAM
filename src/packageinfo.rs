//! Reader for Steam's appcache/packageinfo.vdf: which app ids belong to the cached packages.

use std::collections::BTreeSet;

use crate::kv::{Value, parse_binary};

const V27: u32 = 0x0656_5527;
const V28: u32 = 0x0656_5528;
const TERMINATOR: u32 = 0xFFFF_FFFF;

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?.first_chunk().map(|b| u32::from_le_bytes(*b))
}

/// Returns `None` if the file is damaged or in a format this doesn't know.
pub fn package_app_ids(data: &[u8]) -> Option<BTreeSet<u32>> {
    // sha1 and change number, then an access token since v28
    let header = match read_u32(data, 0)? {
        V27 => 20 + 4,
        V28 => 20 + 4 + 8,
        _ => return None,
    };
    let mut pos = 8; // magic, universe
    let mut apps = BTreeSet::new();
    while let Some(package) = read_u32(data, pos) {
        if package == TERMINATOR {
            break;
        }
        let (root, end) = parse_binary(data, pos + 4 + header).ok()?;
        pos = end;
        let section = root.get(&package.to_string()).and_then(Value::as_map).unwrap_or(&root);
        if let Some(ids) = section.get("appids").and_then(Value::as_map) {
            apps.extend(ids.values().filter_map(|v| v.to_string().parse::<u32>().ok()).filter(|&id| id > 0));
        }
    }
    Some(apps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{kv, packageinfo};

    #[test]
    fn v28() {
        let data = packageinfo(
            &[
                (0, kv!({"0": {"packageid": 0, "appids": {"0": 10, "1": 20}}})),
                (55, kv!({"55": {"packageid": 55, "appids": {"0": 30}}})),
            ],
            V28,
        );
        assert_eq!(package_app_ids(&data), Some(BTreeSet::from([10, 20, 30])));
    }

    #[test]
    fn v27_has_no_token() {
        let data = packageinfo(&[(5, kv!({"5": {"appids": {"0": 99}}}))], V27);
        assert_eq!(package_app_ids(&data), Some(BTreeSet::from([99])));
    }

    #[test]
    fn unsupported_or_short() {
        assert_eq!(package_app_ids(b"\x01\x02\x03\x04\x00\x00\x00\x00"), None);
        assert_eq!(package_app_ids(b""), None);
    }
}
