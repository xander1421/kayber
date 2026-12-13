//! Code drills consume only explicit drops and paste events while Code settings are open.
use egui::{DroppedFileHandle, Ui};
use keybr_engine::corpus::CodeLanguage;
use keybr_engine::developer::{CodePractice, MAX_SOURCE_BYTES};
use std::sync::{Arc, OnceLock};

type Source = Result<String, &'static str>;
type Import = Arc<OnceLock<Source>>;
const TOO_LARGE: &str = "Choose up to 256 KiB of source in total.";
const UNREADABLE: &str = "Drop individual text files, or paste a snippet.";

#[cfg(not(target_arch = "wasm32"))]
fn read_files(files: Vec<DroppedFileHandle>) -> Source {
    use std::{fs, io::Read};
    let mut source = String::new();
    for file in files {
        let path = file.path();
        if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
            return Err(UNREADABLE);
        }
        if !source.is_empty() {
            source.push('\n');
        }
        fs::File::open(path)
            .map_err(|_| UNREADABLE)?
            .take((MAX_SOURCE_BYTES + 1 - source.len()) as u64)
            .read_to_string(&mut source)
            .map_err(|_| UNREADABLE)?;
        if source.len() > MAX_SOURCE_BYTES {
            return Err(TOO_LARGE);
        }
    }
    Ok(source)
}

#[cfg(target_arch = "wasm32")]
async fn read_files(files: Vec<DroppedFileHandle>) -> Source {
    let mut source = String::new();
    for file in files {
        if !source.is_empty() {
            source.push('\n');
        }
        if file.web_file().ok_or(UNREADABLE)?.size() + source.len() as f64 > MAX_SOURCE_BYTES as f64
        {
            return Err(TOO_LARGE);
        }
        let bytes = file.bytes_async().await.map_err(|_| UNREADABLE)?;
        source.push_str(std::str::from_utf8(&bytes).map_err(|_| UNREADABLE)?);
    }
    Ok(source)
}

pub(super) fn source_picker(ui: &mut Ui, lang: &mut CodeLanguage, code: &mut CodePractice) -> bool {
    let mut changed = false;
    ui.label("Source");
    egui::ComboBox::from_id_salt("code_language")
        .selected_text(if code.is_local() {
            "Local code"
        } else {
            lang.label()
        })
        .show_ui(ui, |ui| {
            for option in CodeLanguage::ALL {
                let selected = !code.is_local() && *lang == option;
                if ui.selectable_label(selected, option.label()).clicked() && !selected {
                    code.clear();
                    *lang = option;
                    changed = true;
                }
            }
        });
    if code.is_local() && ui.button("Clear local code").clicked() {
        code.clear();
        changed = true;
    }
    changed
}

pub(super) fn import_controls(ui: &mut Ui, code: &mut CodePractice, reset: bool) -> bool {
    let id = ui.scope_id().with("import_code");
    let error = id.with("error");
    if reset {
        ui.data_mut(|d| {
            d.remove::<Import>(id);
            d.remove::<&'static str>(error);
        });
    }

    let shortcut = if ui.ctx().os().is_mac() {
        "⌘V"
    } else {
        "Ctrl+V"
    };
    ui.label(format!(
        "Drop up to 32 source files or paste code ({shortcut}). Limit 256 KiB of ASCII text."
    ));
    ui.weak(
        "Spaces replace tabs and line breaks. Local code and results stay out of saved history.",
    );

    let (files, paste) = ui.input(|i| {
        let paste = i.events.iter().find_map(|event| match event {
            egui::Event::Paste(text) => Some(if text.len() <= MAX_SOURCE_BYTES {
                Ok(text.clone())
            } else {
                Err(TOO_LARGE)
            }),
            _ => None,
        });
        (i.raw.dropped_files.clone(), paste)
    });
    if !files.is_empty() || paste.is_some() {
        let pending = Import::default();
        ui.data_mut(|d| {
            d.insert_temp(id, pending.clone());
            d.remove::<&'static str>(error);
        });
        if let Some(source) = paste {
            let _ = pending.set(source);
        } else if files.len() > 32 {
            let _ = pending.set(Err("Drop up to 32 source files at a time."));
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            let _ = pending.set(read_files(files));
            #[cfg(target_arch = "wasm32")]
            {
                let ctx = ui.ctx().clone();
                wasm_bindgen_futures::spawn_local(async move {
                    let _ = pending.set(read_files(files).await);
                    ctx.request_repaint();
                });
            }
        }
    }

    if let Some(pending) = ui.data(|d| d.get_temp::<Import>(id)) {
        if let Some(source) = pending.get() {
            ui.data_mut(|d| d.remove::<Import>(id));
            match source
                .as_deref()
                .map_err(|&e| e)
                .and_then(|s| code.import(s))
            {
                Ok(()) => return true,
                Err(reason) => {
                    ui.data_mut(|d| d.insert_temp(error, reason));
                }
            }
        } else {
            ui.spinner();
        }
    }
    if let Some(reason) = ui.data(|d| d.get_temp::<&'static str>(error)) {
        ui.colored_label(ui.visuals().error_fg_color, reason);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_runs_once_and_failed_import_keeps_active_drill() {
        let ctx = egui::Context::default();
        let mut code = CodePractice::default();
        for (input, expected) in [
            (Some("let a = 2;"), true),
            (None, false),
            (Some("x\0y"), false),
            (Some(""), false),
        ] {
            let raw = egui::RawInput {
                events: input
                    .into_iter()
                    .map(|s| egui::Event::Paste(s.into()))
                    .collect(),
                ..Default::default()
            };
            let mut changed = false;
            let mut out = ctx.run_ui(raw, |ui| changed |= import_controls(ui, &mut code, false));
            out.textures_delta.clear();
            assert_eq!(expected, changed);
            assert!(code.is_local());
        }
    }
}
