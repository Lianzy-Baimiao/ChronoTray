//! Exact-build SystemTray entry points, resolved from the matching Microsoft
//! PDB offline. Reject changed images and pre-existing function patches.
use litetray_adapter_protocol::compatibility::{ResolvedTray, TrayAbi};
pub(crate) struct DragAddresses {
    pub bounds: usize,
    pub scale: usize,
    pub scale_callers: [usize; 3],
}

// Exact SystemTray images only. The normal notification-area rectangle is
// independent of DragDropManager's borrowed FrameworkElement overload.
fn drag_layout(hash: &str) -> Option<DragAddresses> {
    match hash {
        "c5f5260a2a56c4d7b0ee25978aa06c387b5ddffc57c5fe412be429d1289913ce" => Some(DragAddresses {
            bounds: 0xab658,
            scale: 0x608cc,
            scale_callers: [0x6069d, 0xaad78, 0x17b672],
        }),
        "9772d19ec44f22ab2fcb976941d6ba6d1e66aabfb9d66367723bb9154ce7769f"
        | "aa258b28f6c7afa5d74b2baf46f2d9d6a13777bdfa608d51043a4e696724fcb2" => {
            Some(DragAddresses {
                bounds: 0xa8320,
                scale: 0x5fe7c,
                scale_callers: [0x5fc4d, 0xa79d8, 0x175cee],
            })
        }
        "a4db88ea6bc6a18cab22341042b1b7994a12e34de5b197a96c8584d2310e07ed" => Some(DragAddresses {
            bounds: 0xa9304,
            scale: 0x601cc,
            scale_callers: [0x5fddd, 0xa89c4, 0x173e99],
        }),
        // SystemTray.dll from 26340.10280 and 29728.1002 respectively.
        // Return addresses correspond to HotSpotOffset, ElementPointToScreenPoint
        // and DragWindow. ScreenRectForElement applies its own XamlRoot scale.
        "76f559767ce4ae936065df6146d93ba02ecf5807b1e6409c9af3548435f4fb4e" => Some(DragAddresses {
            bounds: 0xac674,
            scale: 0x631fc,
            scale_callers: [0x62e0d, 0xabd34, 0x175ff9],
        }),
        "497d082b1b0af6f3ce84da6a55c2f962cc0f3e62e0e8a1ee3c569f71913ea98e" => Some(DragAddresses {
            bounds: 0xa7840,
            scale: 0x5f2fc,
            scale_callers: [0x5f0cd, 0xa6ef8, 0x175a9e],
        }),
        _ => None,
    }
}

fn drag_addresses(module: usize, hash: &str) -> Option<DragAddresses> {
    let mut layout = drag_layout(hash)?;
    let matches = |address: usize, bytes: &[u8]| unsafe {
        crate::inspect::check_region(address, bytes.len(), module, true).is_ok()
            && crate::read_memory(address, bytes.len()).as_deref() == Some(bytes)
    };
    let scale_prefix = if layout.scale == 0x608cc {
        [
            0x40, 0x53, 0x48, 0x83, 0xec, 0x40, 0x48, 0x8b, 0x05, 0x67, 0xa7, 0x18, 0x00, 0x48,
            0x33, 0xc4,
        ]
    } else {
        [
            0x48, 0x89, 0x5c, 0x24, 0x10, 0x55, 0x48, 0x8b, 0xec, 0x48, 0x83, 0xec, 0x50, 0x48,
            0x8b, 0x05,
        ]
    };
    layout.scale = module.checked_add(layout.scale)?;
    layout.bounds = module.checked_add(layout.bounds)?;
    if !matches(layout.scale, &scale_prefix)
        || !matches(
            layout.bounds,
            &[
                0x40, 0x55, 0x53, 0x56, 0x57, 0x41, 0x56, 0x48, 0x8b, 0xec, 0x48, 0x83, 0xec, 0x70,
                0x0f, 0x29,
            ],
        )
    {
        return None;
    }
    // Only these three E8 calls consume the view DPI for the visual hotspot,
    // pointer-to-screen conversion (move and release), and drag window size.
    for next in &mut layout.scale_callers {
        *next = module.checked_add(*next)?;
        let offset = i32::try_from(layout.scale as i64 - *next as i64).ok()?;
        let mut call = [0xe8; 5];
        call[1..].copy_from_slice(&offset.to_le_bytes());
        if !matches(*next - 5, &call) {
            return None;
        }
    }
    Some(layout)
}

pub(crate) fn resolve(tray: &ResolvedTray) -> Result<([usize; 3], Option<DragAddresses>), String> {
    unsafe {
        match tray.abi {
            TrayAbi::SystemTrayCoordinatesX64V1
            | TrayAbi::SystemTrayDragDropBorrowedCoordinatesX64V1 => {}
        }
        let module = crate::compatibility::loaded(&tray.module)?;
        let mut addresses = [0; 3];
        for (index, entry) in tray.entries.iter().enumerate() {
            let address = module
                .checked_add(entry.rva as usize)
                .ok_or("托盘入口地址溢出")?;
            crate::inspect::check_region(address, 16, module, true)?;
            if crate::read_memory(address, 16).as_deref() != Some(entry.prologue.as_slice()) {
                return Err("托盘坐标入口已变化或已被其他组件改写".into());
            }
            addresses[index] = address;
        }
        let drag = if tray.abi == TrayAbi::SystemTrayCoordinatesX64V1 {
            drag_addresses(module, &tray.module.sha256)
        } else {
            None
        };
        Ok((addresses, drag))
    }
}
