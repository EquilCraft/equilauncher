//! The family and the weight of an sfnt font (TTF/OTF), read from its tables.

/// The family name and the weight class of a font file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontInfo {
    pub family: String,
    pub weight: u16,
}

/// The weight of a font without an `OS/2` table.
const DEFAULT_WEIGHT: u16 = 400;
/// "Typographic family" and "family".
const NAME_IDS: [u16; 2] = [16, 1];

pub fn read(bytes: &[u8]) -> Result<FontInfo, String> {
    match bytes.get(..4) {
        Some([0, 1, 0, 0] | b"OTTO" | b"true") => {}
        _ => return Err("not a TTF or OTF font (no sfnt header)".into()),
    }
    let name = table(bytes, *b"name")?.ok_or("the font has no `name` table")?;
    let family = family(name).ok_or("the font has no family name")?;
    let weight = match table(bytes, *b"OS/2")? {
        Some(os2) => u16_at(os2, 4).ok_or("the `OS/2` table is too short")?,
        None => DEFAULT_WEIGHT,
    };
    Ok(FontInfo { family, weight })
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The bytes of the table `tag`, if the directory lists it.
fn table(bytes: &[u8], tag: [u8; 4]) -> Result<Option<&[u8]>, String> {
    const BROKEN: &str = "the font's table directory is cut short";
    let count = usize::from(u16_at(bytes, 4).ok_or(BROKEN)?);
    for i in 0..count {
        let entry = 12 + i * 16;
        let entry_tag = bytes.get(entry..entry + 4).ok_or(BROKEN)?;
        if entry_tag != tag {
            continue;
        }
        let offset = u32_at(bytes, entry + 8).ok_or(BROKEN)? as usize;
        let length = u32_at(bytes, entry + 12).ok_or(BROKEN)? as usize;
        let end = offset.checked_add(length).ok_or(BROKEN)?;
        let data = bytes
            .get(offset..end)
            .ok_or("a table of the font lies outside the file")?;
        return Ok(Some(data));
    }
    Ok(None)
}

/// Name id 16, else 1; each from platform 3 (UTF-16BE), else platform 1.
fn family(name: &[u8]) -> Option<String> {
    let count = usize::from(u16_at(name, 2)?);
    let strings = usize::from(u16_at(name, 4)?);
    let find = |id: u16, platform: u16| {
        (0..count).find_map(|i| {
            let record = 6 + i * 12;
            let field = |n: usize| u16_at(name, record + n * 2);
            if field(0)? != platform || field(3)? != id {
                return None;
            }
            let start = strings + usize::from(field(5)?);
            let raw = name.get(start..start + usize::from(field(4)?))?;
            let text = if platform == 3 {
                let units: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes(*pair))
                    .collect();
                String::from_utf16(&units).ok()?
            } else {
                // Mac Roman equals Latin-1 for ASCII, which family names use.
                raw.iter().map(|&b| char::from(b)).collect()
            };
            Some(text).filter(|t| !t.is_empty())
        })
    };
    NAME_IDS
        .into_iter()
        .find_map(|id| find(id, 3).or_else(|| find(id, 1)))
}
