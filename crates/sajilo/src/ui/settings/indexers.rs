//! Settings: torrent indexers, their templates and tests, the Prowlarr
//! import and Sajilo's own Torznab server.

use super::{
    ACCENT, Align, Icon, Indexer, Kind, Layout, RichText, Sense, ServerSettings, ServerStatus,
    TextEdit, Ui, divider, egui, icons, row, step_button, theme, vec2,
};
use crate::ui::i18n::{t, tf};

/// The viewer's indexers for the Search page: each a Torznab API or an RSS feed,
/// with its address, key, an on/off switch, a connection test and a remove button.
pub(super) fn indexers(ui: &mut Ui, list: &mut Vec<Indexer>) {
    ui.add_space(14.0);
    ui.add(
        egui::Label::new(
            RichText::new(
                t("Search uses the indexers you add here: Torznab APIs (Jackett, Prowlarr or a tracker's own) and torrent RSS feeds that projects publish. Sajilo doesn't include any."),
            )
            .size(12.5)
            .color(theme::muted()),
        )
        .wrap(),
    );
    ui.add_space(10.0);
    prowlarr_import(ui, list);
    ui.add_space(10.0);
    let mut remove = None;
    for (index, indexer) in list.iter_mut().enumerate() {
        let id = ui.scope_id().with(("indexer", index));
        egui::Frame::new()
            .fill(theme::wash(5))
            .corner_radius(theme::RADIUS_LG)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                indexer_card(ui, id, indexer, &mut remove, index);
            });
        ui.add_space(8.0);
    }
    if let Some(index) = remove {
        list.remove(index);
    }
    ui.horizontal(|ui| {
        if ui
            .button(icons::with_label(Icon::Plus, "Add Torznab indexer"))
            .clicked()
        {
            list.push(Indexer::new(Kind::Torznab));
        }
        if ui
            .button(icons::with_label(Icon::Rss, "Add RSS feed"))
            .clicked()
        {
            list.push(Indexer::new(Kind::Rss));
        }
        if ui
            .button(icons::with_label(Icon::Braces, "Add JSON API"))
            .clicked()
        {
            list.push(Indexer::new(Kind::Json));
        }
    });
    ui.add_space(8.0);
    templates(ui, list);
    ui.add_space(14.0);
}

/// Importing indexers from a template file, and saving them as one: Sajilo's own
/// JSON format, with keys and credentials left out.
pub(super) fn templates(ui: &mut Ui, list: &mut Vec<Indexer>) {
    let id = ui.scope_id().with("templates");
    let mut message: Option<(String, bool)> = ui.data_mut(|d| d.get_temp(id));
    ui.horizontal(|ui| {
        if ui
            .button(icons::with_label(Icon::FileInput, "Import template…"))
            .on_hover_text(t("Add indexers from a Sajilo template file. Their keys are left for you to fill in."))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("Sajilo indexer template", &["json"])
                .pick_file()
        {
            message = Some(match std::fs::read_to_string(&path)
                .map_err(anyhow::Error::from)
                .and_then(|text| torrent::indexer::template::import(&text))
            {
                Ok(found) => {
                    let total = found.len();
                    let needs_key = found.iter().any(|i| i.kind != Kind::Rss);
                    let added = torrent::indexer::merge(list, found);
                    let mut text = tf(format!("Added {added} of {total} indexers."));
                    if added > 0 && needs_key {
                        text.push_str(" Add your API keys where they need one.");
                    }
                    (text, true)
                }
                Err(e) => (tf(format!("Couldn't import it: {e:#}")), false),
            });
        }
        if !list.is_empty() && ui
            .button(icons::with_label(Icon::FileOutput, "Export as template…"))
            .on_hover_text(t("Save these indexers to share. API keys, credential headers and key parameters are left out."))
            .clicked()
            && let Some(saved) = save_template(list)
        {
            message = Some(saved);
        }
    });
    if let Some((text, ok)) = &message {
        ui.label(RichText::new(text.as_str()).size(12.5).color(if *ok {
            theme::muted()
        } else {
            theme::error()
        }));
    }
    ui.data_mut(|d| match message {
        Some(message) => {
            d.insert_temp(id, message);
        }
        None => d.remove::<(String, bool)>(id),
    });
}

/// Asks where to save `indexers` as a template, and saves it there; says how it
/// went, and whether it worked.
pub(super) fn save_template(indexers: &[Indexer]) -> Option<(String, bool)> {
    let name = match indexers {
        [one] if !one.label().is_empty() => {
            format!("{}.json", one.label().replace(['/', ':', '\\'], "-"))
        }
        _ => "indexers.json".to_owned(),
    };
    let path = rfd::FileDialog::new()
        .add_filter("Sajilo indexer template", &["json"])
        .set_file_name(name)
        .save_file()?;
    let saved = torrent::indexer::template::export(indexers)
        .and_then(|text| torrent::library::write_atomically(&path, text.as_bytes()));
    Some(match saved {
        Ok(()) => (tf(format!("Saved {} without keys.", path.display())), true),
        Err(e) => (tf(format!("Couldn't save it: {e:#}")), false),
    })
}

/// The JSON API description: request, where the results are and what each field
/// is, with problems listed as they are typed.
pub(super) fn json_settings(ui: &mut Ui, id: egui::Id, indexer: &mut Indexer) {
    use torrent::indexer::json::{CategoryMap, Method};
    let api_key = indexer.api_key.clone();
    let api = &mut indexer.json;
    ui.add_space(6.0);
    ui.checkbox(
        &mut indexer.allow_local,
        "Allow addresses on this computer or local network",
    )
    .on_hover_text(t("Off by default so a typed URL can't reach private services. Turn on only for an API you run yourself."));
    egui::CollapsingHeader::new(RichText::new(t("API settings")).size(13.0))
        .id_salt(id.with("json"))
        .default_open(indexer.url.trim().is_empty())
        .show(ui, |ui| {
            hint(ui, "Placeholders: {query} {category} {offset} {limit} {page} {apikey}. Paths are dotted field names such as data.items or files.0.size.");
            labelled(ui, "Search path", |ui| {
                sized_field(ui, &mut api.path, "/search", false, 260.0);
                for (method, label) in [(Method::Get, "GET"), (Method::Post, "POST (JSON body)")] {
                    ui.selectable_value(&mut api.method, method, label);
                }
            });
            pairs(ui, "Parameters", &mut api.params, "q", "{query}", false);
            pairs(ui, "Headers", &mut api.headers, "Authorization", "Bearer {apikey}", true);
            labelled(ui, "Results list", |ui| {
                sized_field(ui, &mut api.results_path, "empty if the answer is the list", false, 260.0);
            });
            labelled(ui, "Total count", |ui| {
                sized_field(ui, &mut api.total_path, "optional, e.g. total", false, 260.0);
            });
            ui.add_space(4.0);
            ui.label(RichText::new(t("Fields in each result")).size(12.5).strong());
            let fields = &mut api.fields;
            egui::Grid::new(id.with("fields"))
                .num_columns(4)
                .striped(false)
                .spacing(vec2(10.0, 6.0))
                .show(ui, |ui| {
                    let rows: [(&str, &mut String); 10] = [
                        ("Title *", &mut fields.title),
                        ("Info hash", &mut fields.infohash),
                        ("Magnet", &mut fields.magnet),
                        ("Download URL", &mut fields.download),
                        ("Seeders", &mut fields.seeders),
                        ("Leechers", &mut fields.leechers),
                        ("Size (bytes)", &mut fields.size),
                        ("Category", &mut fields.category),
                        ("Details page", &mut fields.details),
                        ("Published", &mut fields.published),
                    ];
                    for (index, (label, value)) in rows.into_iter().enumerate() {
                        ui.label(RichText::new(label).size(12.5).color(theme::muted()));
                        sized_field(ui, value, "not given", false, 180.0);
                        if index % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
            hint(ui, "* Needed, plus an info hash, magnet or download URL. With only a hash, Sajilo builds the magnet link.");
            ui.add_space(4.0);
            ui.label(RichText::new(t("Categories")).size(12.5).strong());
            hint(ui, "The API's own value for each category, used for {category} and to label results.");
            let mut remove = None;
            for (index, map) in api.categories.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt(id.with(("cat", index)))
                        .selected_text(category_name(map.torznab))
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for (torznab, name) in TORZNAB_CATEGORIES {
                                ui.selectable_value(&mut map.torznab, *torznab, *name);
                            }
                        });
                    sized_field(ui, &mut map.value, "the API's value", false, 180.0);
                    if step_button(ui, Icon::X, true).clicked() {
                        remove = Some(index);
                    }
                });
            }
            if let Some(index) = remove {
                api.categories.remove(index);
            }
            if ui.small_button(icons::with_label(Icon::Plus, "Map a category")).clicked() {
                api.categories.push(CategoryMap {
                    torznab: 5000,
                    value: String::new(),
                });
            }
        });
    for problem in api.problems(&api_key) {
        ui.label(
            RichText::new(icons::with_label(Icon::TriangleAlert, &problem))
                .size(12.0)
                .color(theme::warn()),
        );
    }
}

pub(super) const TORZNAB_CATEGORIES: &[(u32, &str)] = &[
    (2000, "Movies"),
    (2040, "Movies/HD"),
    (3000, "Audio"),
    (4000, "Software"),
    (5000, "TV"),
    (5040, "TV/HD"),
    (7000, "Books"),
    (8000, "Other"),
];

pub(super) fn category_name(id: u32) -> String {
    TORZNAB_CATEGORIES
        .iter()
        .find(|(c, _)| *c == id)
        .map_or_else(|| id.to_string(), |(_, name)| (*name).to_owned())
}

pub(super) fn hint(ui: &mut Ui, text: &str) {
    let text = crate::ui::i18n::t(text);
    ui.add(egui::Label::new(RichText::new(text).size(11.5).color(theme::muted())).wrap());
}

pub(super) fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized(
            vec2(100.0, 20.0),
            egui::Label::new(RichText::new(label).size(12.5).color(theme::muted())),
        );
        add(ui);
    });
}

/// Editable name/value rows; `secret` masks values (for headers that carry keys).
pub(super) fn pairs(
    ui: &mut Ui,
    label: &str,
    list: &mut Vec<torrent::indexer::json::Pair>,
    name_hint: &str,
    value_hint: &str,
    secret: bool,
) {
    ui.add_space(4.0);
    ui.label(RichText::new(label).size(12.5).strong());
    let mut remove = None;
    for (index, pair) in list.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            sized_field(ui, &mut pair.name, name_hint, false, 160.0);
            let mask = secret && !pair.value.contains('{');
            sized_field(ui, &mut pair.value, value_hint, mask, 240.0);
            if step_button(ui, Icon::X, true).clicked() {
                remove = Some(index);
            }
        });
    }
    if let Some(index) = remove {
        list.remove(index);
    }
    if ui
        .small_button(icons::with_label(
            Icon::Plus,
            &tf(format!(
                "Add {}",
                label.to_lowercase().trim_end_matches('s')
            )),
        ))
        .clicked()
    {
        list.push(torrent::indexer::json::Pair::default());
    }
}

/// Where a connection test is.
#[derive(Clone, Default)]
pub(super) enum TestState {
    #[default]
    Untested,
    Testing,
    Passed(String),
    Failed(String),
}

pub(super) type SharedTest = std::sync::Arc<std::sync::Mutex<TestState>>;

pub(super) fn indexer_card(
    ui: &mut Ui,
    id: egui::Id,
    indexer: &mut Indexer,
    remove: &mut Option<usize>,
    index: usize,
) {
    let test: SharedTest = ui.data_mut(|d| d.get_temp_mut_or_default::<SharedTest>(id).clone());
    let state = test.lock().map(|s| s.clone()).unwrap_or_default();
    ui.horizontal(|ui| {
        let (dot, tip) = match &state {
            TestState::Untested => (theme::wash(50), t("Not tested yet").to_owned()),
            TestState::Testing => (theme::text(), t("Testing…").to_owned()),
            TestState::Passed(what) => (theme::good(), what.clone()),
            TestState::Failed(why) => (theme::error(), why.clone()),
        };
        let (rect, response) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.5, dot);
        response.on_hover_text(tip);
        sized_field(ui, &mut indexer.name, t("Name"), false, 190.0);
        ui.add_space(4.0);
        for (kind, label) in [
            (Kind::Torznab, "Torznab"),
            (Kind::Rss, "RSS feed"),
            (Kind::Json, "JSON API"),
        ] {
            if ui.selectable_label(indexer.kind == kind, label).clicked() && indexer.kind != kind {
                indexer.kind = kind;
                if kind == Kind::Torznab && indexer.api_path.is_empty() {
                    "/api".clone_into(&mut indexer.api_path);
                }
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if step_button(ui, Icon::Trash2, true)
                .on_hover_text(t("Remove this indexer"))
                .clicked()
            {
                *remove = Some(index);
            }
            if step_button(ui, Icon::FileOutput, true)
                .on_hover_text(t(
                    "Save this indexer as a template to share, without its key",
                ))
                .clicked()
                && let Some(text) = save_template(std::slice::from_ref(indexer))
            {
                ui.data_mut(|d| d.insert_temp(id.with("saved"), text));
            }
            ui.add_space(6.0);
            theme::switch(ui, &mut indexer.enabled);
            ui.label(
                RichText::new(t("Use in search"))
                    .size(12.5)
                    .color(theme::muted()),
            );
            ui.add_space(10.0);
            let testing = matches!(state, TestState::Testing);
            if theme::Btn::new(
                &icons::with_label(Icon::PlugZap, t("Test")),
                theme::Kind::Secondary,
            )
            .enabled(!testing)
            .show(ui)
            .clicked()
            {
                start_test(ui.ctx(), &test, indexer.clone());
            }
        });
    });
    if let Some((text, ok)) = ui.data(|d| d.get_temp::<(String, bool)>(id.with("saved"))) {
        ui.label(RichText::new(text).size(12.5).color(if ok {
            theme::muted()
        } else {
            theme::error()
        }));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let available = ui.available_width();
        match indexer.kind {
            Kind::Torznab => {
                let url_width = (available - 360.0).max(220.0);
                sized_field(
                    ui,
                    &mut indexer.url,
                    "Base URL, e.g. http://localhost:9696/1",
                    false,
                    url_width,
                );
                sized_field(ui, &mut indexer.api_path, "/api", false, 140.0);
                sized_field(ui, &mut indexer.api_key, "API key (if needed)", true, 200.0);
            }
            Kind::Rss => {
                let url_width = (available - 220.0).max(220.0);
                sized_field(
                    ui,
                    &mut indexer.url,
                    "Feed URL, e.g. https://example.org/torrents.xml",
                    false,
                    url_width,
                );
                feed_category(ui, id, &mut indexer.categories);
            }
            Kind::Json => {
                let url_width = (available - 220.0).max(220.0);
                sized_field(
                    ui,
                    &mut indexer.url,
                    "Base URL, e.g. https://api.example.org",
                    false,
                    url_width,
                );
                sized_field(ui, &mut indexer.api_key, "API key (if needed)", true, 200.0);
            }
        }
    });
    if indexer.kind == Kind::Json {
        json_settings(ui, id, indexer);
    }
    if indexer.kind == Kind::Torznab && !indexer.url.trim().is_empty() {
        ui.label(
            RichText::new(format!("Requests go to {}", indexer.endpoint()))
                .size(11.5)
                .color(theme::muted()),
        );
    }
    let url = indexer.url.trim();
    if !url.is_empty() && !url.starts_with("http") {
        ui.label(
            RichText::new(t("The URL should start with http:// or https://"))
                .size(12.0)
                .color(theme::error()),
        );
    }
    match &state {
        TestState::Testing => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(t("Testing…"))
                        .size(12.5)
                        .color(theme::muted()),
                );
            });
        }
        TestState::Passed(what) => {
            ui.label(
                RichText::new(icons::with_label(
                    Icon::Check,
                    &tf(format!("Connected: {what}")),
                ))
                .size(12.5)
                .color(theme::good()),
            );
        }
        TestState::Failed(why) => {
            ui.label(
                RichText::new(icons::with_label(Icon::TriangleAlert, why))
                    .size(12.5)
                    .color(theme::error()),
            );
        }
        TestState::Untested => {}
    }
}

pub(super) fn start_test(ctx: &egui::Context, test: &SharedTest, indexer: Indexer) {
    if let Ok(mut state) = test.lock() {
        *state = TestState::Testing;
    }
    let (test, ctx) = (test.clone(), ctx.clone());
    crate::updater::spawn(move || async move {
        let next = match torrent::indexer::test(&indexer).await {
            Ok(what) => TestState::Passed(what),
            Err(why) => TestState::Failed(why.to_string()),
        };
        if let Ok(mut state) = test.lock() {
            *state = next;
        }
        ctx.request_repaint();
    });
}

/// What an RSS feed holds, so category searches skip feeds that can't match.
pub(super) fn feed_category(ui: &mut Ui, id: egui::Id, categories: &mut Vec<u32>) {
    const CHOICES: &[(Option<u32>, &str)] = &[
        (None, "Anything"),
        (Some(2000), "Movies"),
        (Some(5000), "TV"),
        (Some(3000), "Audio"),
        (Some(4000), "Software"),
        (Some(7000), "Books"),
        (Some(8000), "Other"),
    ];
    let current = categories.first().copied();
    let label = CHOICES
        .iter()
        .find(|(c, _)| *c == current)
        .map_or_else(|| t("Custom"), |(_, l)| l);
    egui::ComboBox::from_id_salt(id.with("feed-category"))
        .selected_text(format!("Holds: {label}"))
        .width(180.0)
        .show_ui(ui, |ui| {
            for (choice, name) in CHOICES {
                if ui.selectable_label(current == *choice, *name).clicked() {
                    *categories = choice.iter().copied().collect();
                }
            }
        });
}

/// Sajilo's own Torznab API: a switch, the port, and the URL and key to give
/// Sonarr, Radarr or Prowlarr.
pub(super) fn server(ui: &mut Ui, settings: &mut ServerSettings, status: &ServerStatus) {
    row(
        ui,
        "Serve a Torznab API",
        "Lets apps on this computer (Sonarr, Radarr, Prowlarr) search all your indexers through Sajilo, as one indexer.",
        |ui| {
            theme::switch(ui, &mut settings.enabled);
        },
    );
    // Made here, in the copy being edited, so later edits keep the same key.
    if settings.enabled && settings.api_key.is_empty() {
        settings.api_key = torrent::torznab_server::new_api_key();
    }
    divider(ui);
    row(
        ui,
        t("Port"),
        "On 127.0.0.1, so only this computer can connect.",
        |ui| {
            let mut port = i64::from(settings.port);
            if ui
                .add(
                    egui::DragValue::new(&mut port)
                        .range(1024..=65535)
                        .speed(1.0),
                )
                .changed()
            {
                settings.port = u16::try_from(port).unwrap_or(settings.port);
            }
        },
    );
    if !settings.enabled {
        return;
    }
    divider(ui);
    row(
        ui,
        "URL",
        "Add Sajilo in the other app as a Torznab indexer with this URL.",
        |ui| {
            copy_value(ui, &settings.url(), false);
        },
    );
    divider(ui);
    row(
        ui,
        "API key",
        "The other app sends this key. Make a new one to lock out apps that have the old one.",
        |ui| {
            if ui
                .button(icons::with_label(Icon::RefreshCw, t("New key")))
                .clicked()
            {
                settings.api_key = torrent::torznab_server::new_api_key();
            }
            copy_value(ui, &settings.api_key, true);
        },
    );
    divider(ui);
    ui.add_space(10.0);
    match (&status.listening, &status.error) {
        (_, Some(why)) => {
            ui.label(
                RichText::new(icons::with_label(
                    Icon::TriangleAlert,
                    &tf(format!("Couldn't start: {why}")),
                ))
                .size(12.5)
                .color(theme::error()),
            );
        }
        (Some(url), None) => {
            ui.label(
                RichText::new(icons::with_label(Icon::Check, &format!("Serving at {url}")))
                    .size(12.5)
                    .color(theme::good()),
            );
        }
        (None, None) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(t("Starting…"))
                        .size(12.5)
                        .color(theme::muted()),
                );
            });
        }
    }
    ui.add_space(10.0);
}

/// A value with a Copy button; secrets are shown masked.
pub(super) fn copy_value(ui: &mut Ui, value: &str, secret: bool) {
    if theme::Btn::new(
        &icons::with_label(Icon::Copy, t("Copy")),
        theme::Kind::Secondary,
    )
    .size(theme::Size::Small)
    .show(ui)
    .clicked()
    {
        ui.ctx().copy_text(value.to_owned());
    }
    let shown = if secret && !value.is_empty() {
        format!("{}…", &value[..value.len().min(6)])
    } else {
        value.to_owned()
    };
    ui.label(RichText::new(shown).monospace().size(12.5));
}

/// Where a Prowlarr import is.
#[derive(Clone, Default)]
pub(super) enum ImportState {
    #[default]
    Idle,
    Working,
    Found(Vec<Indexer>),
    Imported {
        added: usize,
        total: usize,
    },
    Failed(String),
}

/// The Prowlarr box's fields, kept between frames.
#[derive(Clone, Default)]
pub(super) struct ProwlarrImport {
    url: String,
    key: String,
    state: std::sync::Arc<std::sync::Mutex<ImportState>>,
}

/// Address and key of a Prowlarr instance, and a button that adds every torrent
/// indexer set up there.
pub(super) fn prowlarr_import(ui: &mut Ui, list: &mut Vec<Indexer>) {
    let id = ui.scope_id().with("prowlarr");
    let mut import: ProwlarrImport =
        ui.data_mut(|d| d.get_temp(id))
            .unwrap_or_else(|| ProwlarrImport {
                url: "http://localhost:9696".to_owned(),
                ..ProwlarrImport::default()
            });
    let mut state = import.state.lock().map(|s| s.clone()).unwrap_or_default();
    if let ImportState::Found(found) = state {
        let total = found.len();
        let added = torrent::indexer::merge(list, found);
        state = ImportState::Imported { added, total };
        if let Ok(mut shared) = import.state.lock() {
            *shared = state.clone();
        }
    }
    egui::Frame::new()
        .fill(ACCENT.gamma_multiply(0.08))
        .stroke(egui::Stroke::new(1.0, ACCENT.gamma_multiply(0.3)))
        .corner_radius(theme::RADIUS_LG)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(t("Import from Prowlarr")).strong());
            ui.label(
                RichText::new(t("Adds every torrent indexer set up in Prowlarr, each with its own switch below. The API key is in Prowlarr under Settings → General."))
                    .size(12.0)
                    .color(theme::muted()),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let url_width = (ui.available_width() - 360.0).max(200.0);
                sized_field(ui, &mut import.url, "http://localhost:9696", false, url_width);
                sized_field(ui, &mut import.key, "Prowlarr API key", true, 200.0);
                let working = matches!(state, ImportState::Working);
                let ready = !working && !import.url.trim().is_empty() && !import.key.trim().is_empty();
                if theme::Btn::new(&icons::with_label(Icon::Download, t("Import")), theme::Kind::Secondary).enabled(ready).min_width(110.0).show(ui).clicked()
                {
                    if let Ok(mut shared) = import.state.lock() {
                        *shared = ImportState::Working;
                    }
                    let (url, key, shared, ctx) = (import.url.clone(), import.key.clone(), import.state.clone(), ui.ctx().clone());
                    crate::updater::spawn(move || async move {
                        let next = match torrent::indexer::prowlarr_indexers(&url, &key).await {
                            Ok(found) => ImportState::Found(found),
                            Err(e) => ImportState::Failed(format!("{e:#}")),
                        };
                        if let Ok(mut shared) = shared.lock() {
                            *shared = next;
                        }
                        ctx.request_repaint();
                    });
                }
            });
            match &state {
                ImportState::Idle | ImportState::Found(_) => {}
                ImportState::Working => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(t("Asking Prowlarr…")).size(12.5).color(theme::muted()));
                    });
                }
                ImportState::Imported { added, total } => {
                    let text = if *total == 0 {
                        "Prowlarr has no torrent indexers set up yet.".to_owned()
                    } else if *added == 0 {
                        tf(format!("All {total} Prowlarr indexers are already here."))
                    } else {
                        tf(format!("Added {added} of {total} indexers from Prowlarr."))
                    };
                    ui.label(RichText::new(text).size(12.5).color(theme::good()));
                }
                ImportState::Failed(why) => {
                    ui.label(RichText::new(why).size(12.5).color(theme::error()));
                }
            }
        });
    ui.data_mut(|d| d.insert_temp(id, import));
}

/// A dark rounded text field of a given width.
pub(super) fn sized_field(ui: &mut Ui, text: &mut String, hint: &str, secret: bool, width: f32) {
    egui::Frame::new()
        .fill(theme::sunken())
        .corner_radius(theme::RADIUS_MD)
        .stroke(egui::Stroke::new(1.0, theme::wash(16)))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.add(
                TextEdit::singleline(text)
                    .hint_text(hint)
                    .password(secret)
                    .frame(egui::Frame::NONE)
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(width - 24.0),
            );
        });
}
