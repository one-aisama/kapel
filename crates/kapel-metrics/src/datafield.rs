//! Data fields of journal events: strings that are not blank, and the `no_data` list of fields not given.

/// The string at `key` of the event's data; `None` when missing, not a string or empty after trim.
pub(crate) fn text_field<'a>(event: &'a kapel_journal::Recorded, key: &str) -> Option<&'a str> {
    let value = event.event().data.as_ref()?.get(key)?.as_str()?;
    (!value.trim().is_empty()).then_some(value)
}

/// Whether data `no_data` lists `field`; `None` when `no_data` is present but is not a list of strings.
pub(crate) fn no_data(event: &kapel_journal::Recorded, field: &str) -> Option<bool> {
    let Some(value) = event.event().data.as_ref().and_then(|data| data.get("no_data")) else {
        return Some(false);
    };
    value
        .as_array()?
        .iter()
        .try_fold(false, |listed, name| Some(listed | (name.as_str()? == field)))
}
