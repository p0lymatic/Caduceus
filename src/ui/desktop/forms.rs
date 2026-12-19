use super::*;

enum Field {
    Line(gtk4::Entry),
    Secret(gtk4::PasswordEntry),
    Multi(gtk4::TextBuffer),
    Check(gtk4::Switch),
    Choice(gtk4::DropDown, Vec<Value>),
}

impl Field {
    fn value(&self) -> Value {
        match self {
            Self::Line(e) => json!(e.text().trim()),
            Self::Secret(e) => json!(e.text().as_str()),
            Self::Multi(b) => json!(b.text(&b.start_iter(), &b.end_iter(), false).as_str()),
            Self::Check(c) => json!(c.is_active()),
            Self::Choice(c, values) => values
                .get(c.selected() as usize)
                .cloned()
                .unwrap_or_default(),
        }
    }
}

/// A form keeps the initial display values so editing one property cannot
/// accidentally reset unrelated optional flags to an application's defaults.
pub(super) struct Form {
    page: Page,
    fields: Vec<(String, Field, Value)>,
}

impl Form {
    pub fn new(page: &Page) -> Self {
        Self {
            page: page.clone(),
            fields: vec![],
        }
    }
    fn add(&mut self, key: &str, field: Field) {
        let initial = field.value();
        self.fields.push((key.into(), field, initial));
    }
    pub fn line(&mut self, key: &str, title: &str, value: &str, hint: &str) -> gtk4::Entry {
        let e = gtk4::Entry::builder()
            .text(value)
            .placeholder_text(hint)
            .hexpand(true)
            .build();
        let lab = heading(title);
        lab.set_mnemonic_widget(Some(&e));
        self.page.append(&lab);
        self.page.append(&e);
        self.add(key, Field::Line(e.clone()));
        e
    }
    pub fn secret(&mut self, key: &str, title: &str, hint: &str) {
        let e = gtk4::PasswordEntry::builder()
            .show_peek_icon(true)
            .placeholder_text(hint)
            .build();
        let lab = heading(title);
        lab.set_mnemonic_widget(Some(&e));
        self.page.append(&lab);
        self.page.append(&e);
        self.add(key, Field::Secret(e));
    }
    pub fn multi(&mut self, key: &str, title: &str, value: &str) -> gtk4::TextBuffer {
        let view = gtk4::TextView::builder()
            .wrap_mode(gtk4::WrapMode::WordChar)
            .top_margin(10)
            .bottom_margin(10)
            .left_margin(12)
            .right_margin(12)
            .accepts_tab(false)
            .build();
        let buffer = view.buffer();
        buffer.set_text(value);
        let lab = heading(title);
        lab.set_mnemonic_widget(Some(&view));
        self.page.append(&lab);
        self.page.append(
            &gtk4::ScrolledWindow::builder()
                .height_request(128)
                .child(&view)
                .css_classes(["desktop-editor"])
                .build(),
        );
        self.add(key, Field::Multi(buffer.clone()));
        buffer
    }
    pub fn check(&mut self, key: &str, title: &str, value: bool) {
        let row = line(12);
        let c = gtk4::Switch::builder()
            .active(value)
            .valign(gtk4::Align::Center)
            .build();
        let lab = label(title);
        lab.set_mnemonic_widget(Some(&c));
        row.append(&lab);
        row.append(&c);
        self.page.append(&row);
        self.add(key, Field::Check(c));
    }
    pub fn choice(&mut self, key: &str, title: &str, selected: &Value, choices: &[(Value, &str)]) {
        let labels: Vec<_> = choices.iter().map(|(_, s)| *s).collect();
        let picker = gtk4::DropDown::from_strings(&labels);
        picker.set_selected(
            choices
                .iter()
                .position(|(id, _)| id == selected)
                .unwrap_or(0) as u32,
        );
        let lab = heading(title);
        lab.set_mnemonic_widget(Some(&picker));
        self.page.append(&lab);
        self.page.append(&picker);
        self.add(
            key,
            Field::Choice(picker, choices.iter().map(|(id, _)| id.clone()).collect()),
        );
    }
    pub fn submit<F, Fut>(self, title: &str, handler: F)
    where
        F: Fn(Page, Value, Value) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        let save = button(title);
        save.add_css_class("suggested-action");
        if let Some(h) = self.page.header.upgrade() {
            if let Some(old) = self
                .page
                .submit_button
                .borrow()
                .as_ref()
                .and_then(|b| b.upgrade())
            {
                h.remove(&old);
            }
            *self.page.submit_button.borrow_mut() = Some(save.downgrade());
        }
        self.page.header(&save);
        let fields = self.fields;
        self.page.action(&save, move |p| {
            let mut all = json!({});
            let mut changed = json!({});
            for (name, field, initial) in &fields {
                let value = field.value();
                if value != *initial {
                    changed[name] = value.clone();
                }
                all[name] = value;
            }
            handler(p, all, changed)
        });
    }
}
