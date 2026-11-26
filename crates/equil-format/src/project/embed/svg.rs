//! The size of an SVG, read from its root element.

/// The width and height of the root `<svg>`: from `viewBox`, else from the
/// numeric `width` and `height` (an optional `px` unit).
pub fn size(text: &str) -> Result<(f32, f32), String> {
    let tag = root_tag(text).ok_or("no root <svg> element")?;
    let attrs = attributes(tag);
    let get = |name: &str| {
        attrs
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, value)| *value)
    };
    if let Some(size) = get("viewBox").and_then(view_box) {
        return Ok(size);
    }
    let width = get("width").and_then(length);
    let height = get("height").and_then(length);
    match (width, height) {
        (Some(w), Some(h)) => Ok((w, h)),
        _ => Err("the root <svg> has neither a valid viewBox nor numeric width and height".into()),
    }
}

/// The text of the root start tag after `<svg`, without the final `>`.
fn root_tag(text: &str) -> Option<&str> {
    let mut rest = text;
    loop {
        rest = &rest[rest.find('<')?..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = &after[after.find("-->")? + 3..];
        } else if let Some(after) = rest.strip_prefix("<?") {
            rest = &after[after.find("?>")? + 2..];
        } else if let Some(after) = rest.strip_prefix("<!") {
            rest = skip_declaration(after)?;
        } else {
            let after = rest.strip_prefix('<')?;
            let name_end = after
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .unwrap_or(after.len());
            if &after[..name_end] != "svg" {
                return None;
            }
            let body = &after[name_end..];
            return Some(&body[..tag_end(body)?]);
        }
    }
}

/// The text after a `<!DOCTYPE ...>`; its `[...]` subset may contain `>`.
fn skip_declaration(text: &str) -> Option<&str> {
    let mut depth = 0u32;
    for (i, c) in text.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '>' if depth == 0 => return Some(&text[i + 1..]),
            _ => {}
        }
    }
    None
}

/// The index of the `>` that closes a start tag, outside attribute values.
fn tag_end(body: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(i),
            (None, _) => {}
        }
    }
    None
}

/// `name="value"` pairs; a malformed rest of the tag is ignored.
fn attributes(tag: &str) -> Vec<(&str, &str)> {
    let mut attrs = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let Some(name_end) = rest.find(|c: char| c.is_whitespace() || c == '=') else {
            return attrs;
        };
        let name = &rest[..name_end];
        let Some(after) = rest[name_end..].trim_start().strip_prefix('=') else {
            rest = &rest[name_end..];
            continue;
        };
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            return attrs;
        };
        let value = &after[1..];
        let Some(end) = value.find(quote) else {
            return attrs;
        };
        attrs.push((name, &value[..end]));
        rest = &value[end + 1..];
    }
}

fn view_box(value: &str) -> Option<(f32, f32)> {
    let numbers: Vec<f32> = value
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    match numbers[..] {
        [_, _, w, h] if positive(w) && positive(h) => Some((w, h)),
        _ => None,
    }
}

/// A plain number with an optional `px`.
fn length(value: &str) -> Option<f32> {
    let value = value.trim();
    let number = value.strip_suffix("px").unwrap_or(value).trim_end();
    number.parse().ok().filter(|n| positive(*n))
}

fn positive(n: f32) -> bool {
    n.is_finite() && n > 0.0
}
