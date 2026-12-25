//! Reads the forms and tables of the router's web pages. Not a complete HTML parser: it accepts
//! the loose HTML of the router, and ignores what it does not know.

/// Something in a form that has a value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    /// `text`, `submit`, `select` and so on.
    pub kind: String,
    pub name: String,
    pub value: String,
    /// For a `select`: whether the page itself says which option is chosen.
    pub checked: bool,
    /// The choices of a `select`: value and text.
    pub options: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Form {
    pub action: String,
    pub fields: Vec<Field>,
}

/// One row of a table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub cells: Vec<String>,
    pub fields: Vec<Field>,
}

pub fn forms(html: &str) -> Vec<Form> {
    let mut forms: Vec<Form> = Vec::new();
    let mut is_open = false;
    read(html, |event| match event {
        Event::Open("form", tag) => {
            is_open = true;
            forms.push(Form {
                action: tag.get("action").to_owned(),
                fields: Vec::new(),
            });
        }
        Event::Close("form") => is_open = false,
        Event::Field(field) if is_open => {
            if let Some(form) = forms.last_mut() {
                form.fields.push(field);
            }
        }
        _ => {}
    });
    forms
}

/// The rows of all tables. A table inside a cell has its own rows.
pub fn rows(html: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    // The open row of each open table, the innermost last.
    let mut open: Vec<Option<Row>> = vec![None];
    read(html, |event| match event {
        Event::Open("table", _) => open.push(None),
        Event::Close("table") => {
            rows.extend(open.pop().flatten());
            if open.is_empty() {
                open.push(None);
            }
        }
        Event::Open("tr", _) => {
            if let Some(row) = open.last_mut() {
                rows.extend(row.replace(Row::default()));
            }
        }
        Event::Close("tr") => rows.extend(open.last_mut().and_then(Option::take)),
        Event::Open("td" | "th", _) => {
            if let Some(Some(row)) = open.last_mut() {
                row.cells.push(String::new());
            }
        }
        Event::Field(field) => {
            if let Some(Some(row)) = open.last_mut() {
                row.fields.push(field);
            }
        }
        Event::Text(text) => {
            if let Some(Some(row)) = open.last_mut()
                && let Some(cell) = row.cells.last_mut()
            {
                cell.push_str(&text);
            }
        }
        _ => {}
    });
    rows.extend(open.into_iter().flatten());
    for cell in rows.iter_mut().flat_map(|row| &mut row.cells) {
        *cell = one_line(cell);
    }
    rows
}

enum Event<'a> {
    Open(&'a str, &'a Tag),
    Close(&'a str),
    Field(Field),
    Text(String),
}

struct Tag {
    attributes: Vec<(String, String)>,
}

impl Tag {
    fn find(&self, name: &str) -> Option<&str> {
        let mut attributes = self.attributes.iter();
        let (_, value) = attributes.find(|(found, _)| found == name)?;
        Some(value)
    }

    fn get(&self, name: &str) -> &str {
        self.find(name).unwrap_or_default()
    }
}

/// Goes through the page and calls `handle` for everything that matters here.
fn read(html: &str, mut handle: impl FnMut(Event)) {
    let mut rest = html;
    // A `select` is reported when it ends, with all its options.
    let mut select: Option<Field> = None;
    let mut is_in_option = false;
    while !rest.is_empty() {
        let end = rest.find('<').unwrap_or(rest.len());
        let (text, after) = rest.split_at(end);
        if !text.is_empty() {
            let text = decode(text);
            match &mut select {
                Some(field) if is_in_option => {
                    if let Some((_, name)) = field.options.last_mut() {
                        name.push_str(&text);
                    }
                }
                Some(_) => {}
                None => handle(Event::Text(text)),
            }
        }
        rest = after;
        if rest.starts_with("<!--") {
            rest = rest.find("-->").map_or("", |end| &rest[end + 3..]);
            continue;
        }
        let Some(inside) = rest.strip_prefix('<') else {
            break;
        };
        let (inside, is_closing) = match inside.strip_prefix('/') {
            Some(inside) => (inside, true),
            None => (inside, false),
        };
        let length = inside
            .find(|letter: char| !letter.is_ascii_alphanumeric())
            .unwrap_or(inside.len());
        let name = inside[..length].to_ascii_lowercase();
        let (tag, after) = attributes(&inside[length..]);
        rest = after;

        let ends_select = matches!(&*name, "select" | "form" | "table" | "tr" | "td");
        if ends_select && let Some(field) = select.take() {
            handle(Event::Field(finish_select(field)));
        }
        if is_closing {
            is_in_option &= name != "option";
            handle(Event::Close(&name));
            continue;
        }
        match &*name {
            "script" | "style" => {
                let close = format!("</{name}");
                let end = rest.to_ascii_lowercase().find(&close);
                rest = end.map_or("", |end| &rest[end..]);
            }
            "input" => {
                let kind = match tag.get("type") {
                    "" => "text".to_owned(),
                    kind => kind.to_ascii_lowercase(),
                };
                // Browsers send "on" for a checkbox without a value.
                let default = if matches!(&*kind, "checkbox" | "radio") {
                    "on"
                } else {
                    ""
                };
                handle(Event::Field(Field {
                    kind,
                    name: tag.get("name").to_owned(),
                    value: tag.find("value").unwrap_or(default).to_owned(),
                    checked: tag.find("checked").is_some(),
                    options: Vec::new(),
                }));
            }
            "select" => {
                is_in_option = false;
                select = Some(Field {
                    kind: "select".to_owned(),
                    name: tag.get("name").to_owned(),
                    ..Field::default()
                });
            }
            "option" => {
                if let Some(field) = &mut select {
                    is_in_option = true;
                    // An option without a value has its text as value, which comes later.
                    let value = tag.find("value").unwrap_or(NO_VALUE).to_owned();
                    if tag.find("selected").is_some() {
                        field.checked = true;
                        // For now the position. `finish_select()` puts the value there.
                        field.value = field.options.len().to_string();
                    }
                    field.options.push((value, String::new()));
                }
            }
            _ => handle(Event::Open(&name, &tag)),
        }
    }
    if let Some(field) = select {
        handle(Event::Field(finish_select(field)));
    }
}

/// Marks an option without a value until its text is known.
const NO_VALUE: &str = "\0";

fn finish_select(mut field: Field) -> Field {
    for (value, text) in &mut field.options {
        *text = one_line(text);
        if value == NO_VALUE {
            value.clone_from(text);
        }
    }
    // Browsers choose the first option when none is selected.
    let chosen = field.value.parse().unwrap_or(0);
    let chosen: Option<&(String, String)> = field.options.get::<usize>(chosen);
    field.value = chosen.map(|(value, _)| value.clone()).unwrap_or_default();
    field
}

/// Reads the attributes of a tag up to its ">". Returns them and what follows the tag.
fn attributes(text: &str) -> (Tag, &str) {
    let mut attributes = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|letter: char| letter.is_whitespace() || letter == '/');
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix('>') {
            rest = after;
            break;
        }
        // The first letter always belongs to the name, so the loop moves on.
        let end = rest
            .char_indices()
            .skip(1)
            .find(|(_, letter)| letter.is_whitespace() || matches!(letter, '=' | '>' | '/'))
            .map_or(rest.len(), |(index, _)| index);
        let name = rest[..end].to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after
                .chars()
                .next()
                .filter(|letter| matches!(letter, '"' | '\''));
            if let Some(quote) = quote {
                let inside = &after[1..];
                (value, rest) = inside.split_once(quote).unwrap_or((inside, ""));
            } else {
                let end = after
                    .find(|letter: char| letter.is_whitespace() || letter == '>')
                    .unwrap_or(after.len());
                (value, rest) = after.split_at(end);
            }
        }
        attributes.push((name, decode(value)));
    }
    (Tag { attributes }, rest)
}

/// Replaces character references such as `&amp;`. Unknown ones stay as they are.
fn decode(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let known = rest.find(';').and_then(|end| {
            let letter = match &rest[1..end] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                name => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(digits) => u32::from_str_radix(digits, 16),
                        None => number.parse(),
                    };
                    char::from_u32(code.ok()?)?
                }
            };
            Some((letter, end))
        });
        let (letter, end) = known.unwrap_or(('&', 0));
        result.push(letter);
        rest = &rest[end + 1..];
    }
    result.push_str(rest);
    result
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_delete_form() {
        let html = r#"<form action=form2WlAc.cgi method=POST name="formWlAcDel">
            <input type="hidden" name="totalNum" value="0">
            <INPUT TYPE='submit' value="Delete Selected" name=deleteSelFilterMac disabled>
            <input type="submit" value="Delete All" name="deleteAllFilterMac" onClick="return a > b">
            <input type="hidden" value="Send" name="submit.htm?wlactrl.htm"></form>
            <input name="outside">"#;
        let forms = forms(html);
        assert_eq!(forms.len(), 1);
        assert_eq!(forms[0].action, "form2WlAc.cgi");
        let fields: Vec<_> = forms[0]
            .fields
            .iter()
            .map(|field| (&*field.kind, &*field.name, &*field.value))
            .collect();
        assert_eq!(
            fields,
            [
                ("hidden", "totalNum", "0"),
                ("submit", "deleteSelFilterMac", "Delete Selected"),
                ("submit", "deleteAllFilterMac", "Delete All"),
                ("hidden", "submit.htm?wlactrl.htm", "Send"),
            ]
        );
    }

    #[test]
    fn reads_the_chosen_option() {
        let html = "<form><select name=mode><option value=0>Disable\
                    <option value=1 selected>Allow Listed</option></select>\
                    <select name=other><option>First</option><option>Second</select></form>";
        let form = &forms(html)[0];
        let mode = &form.fields[0];
        assert_eq!((&*mode.kind, &*mode.value), ("select", "1"));
        assert_eq!(mode.options[0], ("0".into(), "Disable".into()));
        assert_eq!(mode.options[1], ("1".into(), "Allow Listed".into()));
        // Browsers choose the first option when none is selected.
        assert_eq!(form.fields[1].value, "First");
        assert!(mode.checked && !form.fields[1].checked);
    }

    #[test]
    fn cell_text_is_plain() {
        let html = "<table><tr><td><b>Tom &amp; هاتف</b>&nbsp;</td><TD>a &#60;b&#x3e; &foo;</tr>";
        assert_eq!(rows(html)[0].cells, ["Tom & هاتف", "a <b> &foo;"]);
    }

    #[test]
    fn tables_inside_tables_keep_their_rows() {
        let html = "<table><tr><td>menu<td><table><tr><td>00E086710502</td>\
                    <td><input type=checkbox name=select1 value=ON checked></td></tr>\
                    <tr><td>second</table>after</table>";
        let rows = rows(html);
        let cells: Vec<_> = rows.iter().map(|row| row.cells.join("|")).collect();
        assert_eq!(cells, ["00E086710502|", "second", "menu|after"]);
        assert_eq!(rows[0].fields[0].name, "select1");
        assert!(rows[0].fields[0].checked);
        assert!(rows[2].fields.is_empty());
    }

    #[test]
    fn scripts_and_comments_are_ignored() {
        let html = "<script>if (a < b) document.write('<form action=no>');</script>\
                    <!-- <form action=old> --><form action=yes></form><";
        let forms = forms(html);
        assert_eq!(forms.len(), 1);
        assert_eq!(forms[0].action, "yes");
    }
}
