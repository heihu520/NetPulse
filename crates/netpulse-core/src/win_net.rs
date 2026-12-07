//! Windows native network adapter raw byte-counter collector using `GetIfTable2`
//! and default-route detection using `GetBestInterfaceEx`.

#![cfg(windows)]

use std::net::Ipv4Addr;

use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetBestInterface, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

use crate::network::RawAdapterSample;

const IF_TYPE_LOOPBACK: u32 = 24;

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// Queries all active non-filter, non-loopback network interfaces from Windows.
/// Also returns the preferred default-route interface ID (if discoverable).
pub fn collect_raw_adapters() -> (Vec<RawAdapterSample>, Option<String>) {
    let best_if_index = detect_best_interface_index();
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
        return (Vec::new(), None);
    }

    let rows: &[MIB_IF_ROW2] = unsafe {
        std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize)
    };

    let mut out = Vec::with_capacity(rows.len());
    let mut best_id = None;

    for row in rows {
        let flags = row.InterfaceAndOperStatusFlags._bitfield;
        let is_hardware = (flags & 0x01) != 0;
        let is_filter = (flags & 0x02) != 0;
        if is_filter || row.Type == IF_TYPE_LOOPBACK {
            continue;
        }
        let is_up = row.OperStatus == IfOperStatusUp;
        if !is_up {
            continue;
        }
        let guid = format!("{:032x}", row.InterfaceGuid.to_u128());
        if Some(row.InterfaceIndex) == best_if_index {
            best_id = Some(guid.clone());
        }
        out.push(RawAdapterSample {
            id: guid,
            name: wide_to_string(&row.Alias),
            description: wide_to_string(&row.Description),
            is_hardware,
            if_type: row.Type,
            link_speed_bps: row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed),
            in_octets: row.InOctets,
            out_octets: row.OutOctets,
            is_up,
        });
    }

    unsafe { FreeMibTable(table.cast()) };
    (out, best_id)
}

fn detect_best_interface_index() -> Option<u32> {
    let dest = u32::from_ne_bytes(Ipv4Addr::new(1, 1, 1, 1).octets());
    let mut idx = 0u32;
    let err = unsafe { GetBestInterface(dest, &mut idx) };
    if err == 0 && idx != 0 {
        Some(idx)
    } else {
        None
    }
}
