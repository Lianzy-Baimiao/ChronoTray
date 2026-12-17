//! PE function-override relocations used by the Windows CFG loader.
//! Offsets follow IMAGE_LOAD_CONFIG_DIRECTORY64 and IMAGE_FUNCTION_OVERRIDE_*
//! from the Windows SDK winnt.h. Only an exact CFG dispatch thunk is accepted.
use crate::pe;

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    Ok(u16::from_le_bytes(
        bytes
            .get(offset..offset.checked_add(2).ok_or("CFG 地址溢出")?)
            .ok_or("CFG 数据截断")?
            .try_into()
            .unwrap(),
    ))
}
fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..offset.checked_add(4).ok_or("CFG 地址溢出")?)
            .ok_or("CFG 数据截断")?
            .try_into()
            .unwrap(),
    ))
}
fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, String> {
    Ok(u64::from_le_bytes(
        bytes
            .get(offset..offset.checked_add(8).ok_or("CFG 地址溢出")?)
            .ok_or("CFG 数据截断")?
            .try_into()
            .unwrap(),
    ))
}
fn relative(rva: u32, size: u32, displacement: u32) -> Result<u32, String> {
    u32::try_from(i64::from(rva) + i64::from(size) + i64::from(displacement as i32))
        .map_err(|_| "CFG 相对地址溢出".into())
}

/// Return the image's CFG dispatch pointer slot only when its own DVRT
/// authorizes the REL32 operand of this exact jump to the dispatch thunk.
pub fn dispatch_override(image: &[u8], jump: u32) -> Result<Option<u32>, String> {
    let preferred = pe::preferred_image_base(image)?;
    let header = u32_at(image, 0x3c)? as usize;
    let directory = header
        .checked_add(24 + 112 + 10 * 8)
        .ok_or("CFG 目录溢出")?;
    let load_rva = u32_at(image, directory)?;
    let load_size = u32_at(image, directory + 4)? as usize;
    if load_rva == 0 || load_size < 0xe6 {
        return Ok(None);
    }
    let config = pe::rva_bytes(image, load_rva, 0xe6)?.0;
    if u32_at(config, 0)? < 0xe6 {
        return Ok(None);
    }
    let slot = u64_at(config, 0x78)?
        .checked_sub(preferred)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or("CFG 指针槽无效")?;
    pe::rva_bytes(image, slot, 8)?;
    let (code, section) = pe::rva_bytes(image, jump, 5)?;
    if code[0] != 0xe9 || section.characteristics & 0x20000000 == 0 {
        return Ok(None);
    }
    let original = relative(jump, 5, u32_at(code, 1)?)?;
    let (stub, section) = pe::rva_bytes(image, original, 6)?;
    if stub[..2] != [0xff, 0x25]
        || section.characteristics & 0x20000000 == 0
        || relative(original, 6, u32_at(stub, 2)?)? != slot
    {
        return Ok(None);
    }
    let address = u64_at(config, 0xc0)?;
    let table_rva = if address != 0 {
        address
            .checked_sub(preferred)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or("CFG 动态表地址无效")?
    } else {
        let section = u16_at(config, 0xe4)? as usize;
        if section == 0 {
            return Ok(None);
        }
        pe::sections(image)?
            .get(section - 1)
            .ok_or("CFG 动态表节无效")?
            .rva
            .checked_add(u32_at(config, 0xe0)?)
            .ok_or("CFG 动态表地址溢出")?
    };
    let header = pe::rva_bytes(image, table_rva, 8)?.0;
    if u32_at(header, 0)? != 1 {
        return Ok(None);
    }
    let size = u32_at(header, 4)? as usize;
    if size > 1024 * 1024 {
        return Err("CFG 动态表过大".into());
    }
    let table = pe::rva_bytes(image, table_rva, size + 8)?.0;
    let mut offset = 8;
    let mut matches = 0;
    while offset < table.len() {
        let symbol = u64_at(table, offset)?;
        let size = u32_at(table, offset + 8)? as usize;
        let begin = offset.checked_add(12).ok_or("CFG 动态项溢出")?;
        offset = begin.checked_add(size).ok_or("CFG 动态项溢出")?;
        let data = table.get(begin..offset).ok_or("CFG 动态项截断")?;
        if symbol != 7 {
            continue;
        }
        let info_size = u32_at(data, 0)? as usize;
        let info_end = 4usize.checked_add(info_size).ok_or("CFG 覆盖项溢出")?;
        let info = data.get(..info_end).ok_or("CFG 覆盖项截断")?;
        let mut entry = 4;
        while entry < info.len() {
            let target = u32_at(info, entry)?;
            let rva_size = u32_at(info, entry + 8)? as usize;
            let reloc_size = u32_at(info, entry + 12)? as usize;
            let rvas = entry.checked_add(16).ok_or("CFG 覆盖项溢出")?;
            let blocks = rvas.checked_add(rva_size).ok_or("CFG 覆盖项溢出")?;
            entry = blocks.checked_add(reloc_size).ok_or("CFG 覆盖项溢出")?;
            let alternatives = info.get(rvas..blocks).ok_or("CFG 覆盖地址截断")?;
            let relocations = info.get(blocks..entry).ok_or("CFG 覆盖重定位截断")?;
            if target != original
                || alternatives.is_empty()
                || !rva_size.is_multiple_of(4)
                || alternatives
                    .chunks_exact(4)
                    .any(|value| u32::from_le_bytes(value.try_into().unwrap()) != original)
            {
                continue;
            }
            let mut block = 0;
            while block < relocations.len() {
                let page = u32_at(relocations, block)?;
                let size = u32_at(relocations, block + 4)? as usize;
                if size < 8 || !size.is_multiple_of(4) {
                    return Err("CFG 重定位块尺寸无效".into());
                }
                let end = block.checked_add(size).ok_or("CFG 重定位块溢出")?;
                for item in relocations
                    .get(block + 8..end)
                    .ok_or("CFG 重定位块截断")?
                    .chunks_exact(2)
                {
                    let item = u16::from_le_bytes(item.try_into().unwrap());
                    if item >> 12 == 1
                        && page.checked_add(u32::from(item & 0xfff)) == jump.checked_add(1)
                    {
                        matches += 1;
                    }
                }
                block = end;
            }
        }
    }
    Ok((matches == 1).then_some(slot))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let mut bytes = pe::fixture();
        bytes[0xb0..0xb8].copy_from_slice(&0x180000000u64.to_le_bytes());
        bytes[0x158..0x15c].copy_from_slice(&0x2300u32.to_le_bytes());
        bytes[0x15c..0x160].copy_from_slice(&0xe6u32.to_le_bytes());
        bytes[0xb00..0xb04].copy_from_slice(&0xe6u32.to_le_bytes());
        bytes[0xb78..0xb80].copy_from_slice(&0x1800021f0u64.to_le_bytes());
        bytes[0xbe0..0xbe4].copy_from_slice(&0x400u32.to_le_bytes());
        bytes[0xbe4..0xbe6].copy_from_slice(&2u16.to_le_bytes());
        bytes[0x300..0x305].copy_from_slice(&[0xe9, 0x3b, 0, 0, 0]);
        bytes[0x340..0x342].copy_from_slice(&[0xff, 0x25]);
        bytes[0x342..0x346].copy_from_slice(&(0x21f0u32 - 0x1146).to_le_bytes());
        let table = [
            1u32, 80, 7, 0, 68, 32, 0x1140, 0, 4, 12, 0x1140, 0x1000, 12, 0x1101, 1, 24, 0x10002,
            0x142, 0x10001, 0, 0, 0,
        ];
        for (index, value) in table.iter().enumerate() {
            bytes[0xc00 + index * 4..0xc04 + index * 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }
    #[test]
    fn only_the_loader_declared_cfg_rel32_can_change() {
        let original = fixture();
        assert_eq!(dispatch_override(&original, 0x1100).unwrap(), Some(0x21f0));
        for offset in [
            0x300, 0x301, 0x340, 0x342, 0xbe4, 0xc00, 0xc08, 0xc18, 0xc28, 0xc34, 0xc35,
        ] {
            let mut bytes = original.clone();
            bytes[offset] ^= 1;
            assert_ne!(
                dispatch_override(&bytes, 0x1100).ok().flatten(),
                Some(0x21f0),
                "offset {offset:x}"
            );
        }
        let mut truncated = original;
        truncated[0xc04..0xc08].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(dispatch_override(&truncated, 0x1100).is_err());
    }
}
