//! PDF open parameters on a path (#3425): help systems and other programs start a PDF reader with
//! `manual.pdf#nameddest=Intro` or `manual.pdf#page=12` to show one place in a document. The
//! parameters follow Adobe's public "Parameters for Opening PDF Files": `name=value` pairs after a
//! `#`, separated by `&` or `#`. PdfCraft reads `page` (1-based) and `nameddest`, and, as browsers'
//! PDF viewers do, a fragment without `=` as a destination name. Other parameters (`zoom`, `view`,
//! `pagemode`, `search`, …) are ignored, and the file still opens. A name that holds `#`, `&` or `%`
//! is written with those percent-encoded (`%23`, `%26`, `%25`), as in a URL, and read back decoded
//! (#11063).

use pdfcraft_render::{DestView, RemoteDestination};

/// How many `#` of one path are tried as the end of its file name.
const MAX_CANDIDATES: usize = 32;

/// The file `path` names and the destination its open parameters ask for, when `path` is not a
/// file itself but what comes before one of its `#` is. The first such `#` counts, so a folder or
/// file name may contain `#` too. `None`: open `path` as it is.
pub fn split(path: &str, is_file: impl Fn(&str) -> bool) -> Option<(String, RemoteDestination)> {
    if is_file(path) {
        return None;
    }
    let (file, fragment) = path.match_indices('#').take(MAX_CANDIDATES).find_map(|(i, _)| {
        // `#` is one byte, so `i` and `i + 1` are char boundaries.
        let file = path.get(..i)?;
        is_file(file).then(|| (file, path.get(i + 1..).unwrap_or_default()))
    })?;
    Some((file.to_string(), destination(fragment)))
}

/// The destination of a fragment's parameters; the last `page` or `nameddest` wins, as each
/// parameter is applied in turn. A page before the first, or one that isn't a number, is ignored.
fn destination(fragment: &str) -> RemoteDestination {
    if !fragment.contains('=') {
        return if fragment.is_empty() { RemoteDestination::Default } else { RemoteDestination::Named(percent_decoded(fragment)) };
    }
    let mut destination = RemoteDestination::Default;
    for (key, value) in fragment.split(['&', '#']).filter_map(|p| p.split_once('=')) {
        if key.eq_ignore_ascii_case("page") {
            if let Some(page) = value.trim().parse::<usize>().ok().and_then(|n| n.checked_sub(1)) {
                destination = RemoteDestination::Page { page, view: DestView::Top };
            }
        } else if key.eq_ignore_ascii_case("nameddest") && !value.is_empty() {
            destination = RemoteDestination::Named(percent_decoded(value));
        }
    }
    destination
}

/// `text` with its `%XX` escapes decoded, as a URL fragment is read. Text whose escapes don't decode to UTF-8,
/// or that has a `%` not followed by two hex digits, is a name as written.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
                .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
            let Some(byte) = hex else {
                return text.to_string();
            };
            out.push(byte);
            i += 3;
        } else {
            out.push(b);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |p| names.contains(&p)
    }

    fn page(page: usize) -> RemoteDestination {
        RemoteDestination::Page { page, view: DestView::Top }
    }

    fn named(name: &str) -> RemoteDestination {
        RemoteDestination::Named(name.to_string())
    }

    #[test]
    fn a_named_destination_or_page_after_the_file_name_is_split_off() {
        let manual = files(&[r"C:\Help\manual.pdf"]);
        // #3425: DIgSILENT PowerFactory's F1 help.
        assert_eq!(split(r"C:\Help\manual.pdf#nameddest=Load Flow", &manual), Some((r"C:\Help\manual.pdf".into(), named("Load Flow"))));
        assert_eq!(split(r"C:\Help\manual.pdf#page=12", &manual), Some((r"C:\Help\manual.pdf".into(), page(11))));
        // A bare fragment names a destination, as in a browser.
        assert_eq!(split(r"C:\Help\manual.pdf#intro", &manual), Some((r"C:\Help\manual.pdf".into(), named("intro"))));
    }

    #[test]
    fn several_parameters_apply_in_turn_and_unknown_ones_are_ignored() {
        let pdf = files(&["/docs/a.pdf"]);
        assert_eq!(split("/docs/a.pdf#page=3&zoom=200,0,0", &pdf), Some(("/docs/a.pdf".into(), page(2))));
        assert_eq!(split("/docs/a.pdf#zoom=50#nameddest=x", &pdf), Some(("/docs/a.pdf".into(), named("x"))));
        assert_eq!(split("/docs/a.pdf#nameddest=x&page=4", &pdf), Some(("/docs/a.pdf".into(), page(3))));
        assert_eq!(split("/docs/a.pdf#PAGE=2", &pdf), Some(("/docs/a.pdf".into(), page(1))));
        // The file opens at its default view when nothing can be applied.
        for odd in
            ["/docs/a.pdf#", "/docs/a.pdf#page=0", "/docs/a.pdf#page=two", "/docs/a.pdf#page=-1", "/docs/a.pdf#nameddest=", "/docs/a.pdf#view=Fit"]
        {
            assert_eq!(split(odd, &pdf), Some(("/docs/a.pdf".into(), RemoteDestination::Default)), "{odd}");
        }
        assert_eq!(split("/docs/a.pdf#page=99999999999999999999999", &pdf), Some(("/docs/a.pdf".into(), RemoteDestination::Default)));
    }

    /// #11063: a name holding `#`, `&` or `%` is written percent-encoded, as in a URL, and opens the destination of
    /// that name; text that isn't a valid escape is the name as written.
    #[test]
    fn a_percent_encoded_name_is_read_decoded() {
        let pdf = files(&["/docs/a.pdf"]);
        assert_eq!(split("/docs/a.pdf#nameddest=Q%26A%20%231", &pdf), Some(("/docs/a.pdf".into(), named("Q&A #1"))));
        assert_eq!(split("/docs/a.pdf#nameddest=100%25&page=2", &pdf), Some(("/docs/a.pdf".into(), page(1))));
        assert_eq!(split("/docs/a.pdf#nameddest=100%25", &pdf), Some(("/docs/a.pdf".into(), named("100%"))));
        assert_eq!(split("/docs/a.pdf#th%C3%A9", &pdf), Some(("/docs/a.pdf".into(), named("thé"))));
        for (written, name) in [("100%", "100%"), ("50%off", "50%off"), ("%zz", "%zz"), ("%FF", "%FF")] {
            assert_eq!(split(&format!("/docs/a.pdf#nameddest={written}"), &pdf), Some(("/docs/a.pdf".into(), named(name))), "{written}");
        }
    }

    #[test]
    fn a_path_that_names_a_file_is_left_alone() {
        // A file whose name has a `#` in it, alone and with parameters of its own.
        let hashed = files(&["/docs/C#.pdf", "/docs/#1/a.pdf"]);
        assert_eq!(split("/docs/C#.pdf", &hashed), None);
        assert_eq!(split("/docs/C#.pdf#page=2", &hashed), Some(("/docs/C#.pdf".into(), page(1))));
        assert_eq!(split("/docs/#1/a.pdf#page=2", &hashed), Some(("/docs/#1/a.pdf".into(), page(1))));
        // Nothing before a `#` is a file: the open fails on the path as given.
        assert_eq!(split("/docs/missing.pdf#page=2", &hashed), None);
        assert_eq!(split("/docs/plain.pdf", &hashed), None);
        assert_eq!(split("#", &hashed), None);
    }
}
