use std::collections::HashSet;
use std::path::PathBuf;

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, ExternalPaths, Hsla, ObjectFit,
    PathPromptOptions, SharedString, Window, WindowAppearance, div, img, prelude::*, px, rgb,
};

use crate::convert::{self, ConvertOptions, OutputFormat};

#[derive(Clone, Copy)]
struct Theme {
    bg: Hsla,
    panel: Hsla,
    border: Hsla,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    accent_text: Hsla,
    hover: Hsla,
    drop_highlight: Hsla,
    success: Hsla,
    error: Hsla,
}

impl Theme {
    fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Theme {
                bg: rgb(0x1c1c1f).into(),
                panel: rgb(0x26262b).into(),
                border: rgb(0x3a3a41).into(),
                text: rgb(0xececf1).into(),
                muted: rgb(0x9a9aa5).into(),
                accent: rgb(0x4f8cff).into(),
                accent_text: rgb(0xffffff).into(),
                hover: rgb(0x31313a).into(),
                drop_highlight: rgb(0x22304a).into(),
                success: rgb(0x4cc38a).into(),
                error: rgb(0xff6b6b).into(),
            },
            WindowAppearance::Light | WindowAppearance::VibrantLight => Theme {
                bg: rgb(0xf5f5f7).into(),
                panel: rgb(0xffffff).into(),
                border: rgb(0xdcdce2).into(),
                text: rgb(0x1d1d22).into(),
                muted: rgb(0x6b6b76).into(),
                accent: rgb(0x2563eb).into(),
                accent_text: rgb(0xffffff).into(),
                hover: rgb(0xececf1).into(),
                drop_highlight: rgb(0xe3ecff).into(),
                success: rgb(0x16834f).into(),
                error: rgb(0xc62828).into(),
            },
        }
    }
}

#[derive(Clone)]
enum Status {
    Pending,
    Converting,
    Done {
        output: PathBuf,
        format: OutputFormat,
    },
    Failed(SharedString),
}

struct Item {
    id: u64,
    path: PathBuf,
    name: SharedString,
    size: SharedString,
    status: Status,
}

pub struct ConverterView {
    items: Vec<Item>,
    next_id: u64,
    format: OutputFormat,
    jpeg_quality: u8,
    output_dir: Option<PathBuf>,
    notice: Option<SharedString>,
}

impl ConverterView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        Self {
            items: Vec::new(),
            next_id: 0,
            format: OutputFormat::Png,
            jpeg_quality: 90,
            output_dir: None,
            notice: None,
        }
    }

    fn add_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let existing: HashSet<PathBuf> = self.items.iter().map(|item| item.path.clone()).collect();
        let found = convert::collect_inputs(paths);
        let skipped = paths.len().saturating_sub(found.len());
        for path in found {
            if existing.contains(&path) {
                continue;
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let size = std::fs::metadata(&path)
                .map(|meta| format_size(meta.len()))
                .unwrap_or_default();
            self.items.push(Item {
                id: self.next_id,
                path,
                name: name.into(),
                size: size.into(),
                status: Status::Pending,
            });
            self.next_id += 1;
        }
        // Folders can expand to many files, so only warn when plain files were rejected.
        self.notice = (skipped > 0 && paths.iter().all(|path| path.is_file()))
            .then(|| format!("{skipped} file(s) skipped: not a supported image type.").into());
        cx.notify();
    }

    fn pick_files(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                this.update(cx, |this, cx| this.add_paths(&paths, cx)).ok();
            }
        })
        .detach();
    }

    fn pick_output_dir(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(dir) = paths.pop()
            {
                this.update(cx, |this, cx| {
                    this.output_dir = Some(dir);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Items that the Convert button would process with the current settings.
    fn needs_conversion(&self, item: &Item) -> bool {
        match &item.status {
            Status::Pending | Status::Failed(_) => true,
            Status::Converting => false,
            Status::Done { format, .. } => *format != self.format,
        }
    }

    fn convert_all(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let options = ConvertOptions {
            format: self.format,
            jpeg_quality: self.jpeg_quality,
            output_dir: self.output_dir.clone(),
        };
        let ids: Vec<u64> = self
            .items
            .iter()
            .filter(|item| self.needs_conversion(item))
            .map(|item| item.id)
            .collect();

        for item in self.items.iter_mut().filter(|item| ids.contains(&item.id)) {
            item.status = Status::Converting;
            let id = item.id;
            let path = item.path.clone();
            let options = options.clone();
            let format = options.format;
            let task = cx
                .background_executor()
                .spawn(async move { convert::convert_file(&path, &options) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                this.update(cx, |this, cx| {
                    // The item may have been removed from the list in the meantime.
                    if let Some(item) = this.items.iter_mut().find(|item| item.id == id) {
                        item.status = match result {
                            Ok(output) => Status::Done {
                                output,
                                format,
                            },
                            Err(err) => Status::Failed(format!("{err:#}").into()),
                        };
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        self.notice = None;
        cx.notify();
    }

    fn render_header(&self, theme: Theme) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xl().font_weight(gpui::FontWeight::SEMIBOLD).child("Image Converter"))
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted)
                    .child("Images are converted on this computer. Nothing is uploaded."),
            )
    }

    fn render_list(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyElement = if self.items.is_empty() {
            div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(div().text_lg().child("Drop images or folders here"))
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted)
                        .child("PNG, JPEG, WebP, BMP, GIF, TIFF, ICO, TGA, QOI, PNM"),
                )
                .child(
                    button("add-empty", "Choose images…", theme, true)
                        .on_click(cx.listener(Self::pick_files)),
                )
                .into_any_element()
        } else {
            div()
                .id("item-list")
                .size_full()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(
                    self.items
                        .iter()
                        .map(|item| self.render_item(item, theme, cx))
                        .collect::<Vec<_>>(),
                )
                .into_any_element()
        };

        div()
            .id("drop-zone")
            .flex_1()
            .min_h(px(200.))
            .bg(theme.panel)
            .border_1()
            .border_color(theme.border)
            .rounded_lg()
            .overflow_hidden()
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.bg(theme.drop_highlight).border_color(theme.accent)
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_paths(paths.paths(), cx);
            }))
            .child(content)
    }

    fn render_item(&self, item: &Item, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let id = item.id;
        let status: AnyElement = match &item.status {
            Status::Pending => div()
                .text_color(theme.muted)
                .child("Ready")
                .into_any_element(),
            Status::Converting => div()
                .text_color(theme.muted)
                .child("Converting…")
                .into_any_element(),
            Status::Done { output, .. } => {
                let output = output.clone();
                let name = output
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_color(theme.success).child(format!("✓ {name}")))
                    .child(
                        button(("show", id), "Show", theme, false).on_click(
                            move |_, _, cx: &mut App| cx.reveal_path(&output),
                        ),
                    )
                    .into_any_element()
            }
            Status::Failed(message) => div()
                .text_color(theme.error)
                .max_w(px(320.))
                .child(message.clone())
                .into_any_element(),
        };

        let path = item.path.clone();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .size(px(40.))
                    .flex_none()
                    .rounded_md()
                    .overflow_hidden()
                    .bg(theme.hover)
                    .child(
                        img(path)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .with_fallback(|| div().into_any_element()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(item.name.clone()))
                    .child(div().text_xs().text_color(theme.muted).child(item.size.clone())),
            )
            .child(div().text_sm().child(status))
            .child(
                button(("remove", id), "✕", theme, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.items.retain(|item| item.id != id);
                        cx.notify();
                    },
                )),
            )
            .into_any_element()
    }

    fn render_settings(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let format_picker = div().flex().flex_wrap().gap_2().children(OutputFormat::ALL.map(
            |format| {
                button(
                    ElementId::Name(format!("format-{}", format.extension()).into()),
                    format.label(),
                    theme,
                    format == self.format,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.format = format;
                    cx.notify();
                }))
            },
        ));

        let quality = (self.format == OutputFormat::Jpeg).then(|| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(label("Quality", theme))
                .child(button("quality-down", "−", theme, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.jpeg_quality = this.jpeg_quality.saturating_sub(5).max(10);
                        cx.notify();
                    },
                )))
                .child(
                    div()
                        .w(px(36.))
                        .text_center()
                        .child(self.jpeg_quality.to_string()),
                )
                .child(button("quality-up", "+", theme, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.jpeg_quality = (this.jpeg_quality + 5).min(100);
                        cx.notify();
                    },
                )))
        });

        let output_label: SharedString = match &self.output_dir {
            Some(dir) => dir.display().to_string().into(),
            None => "Same folder as each original".into(),
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(theme.panel)
            .border_1()
            .border_color(theme.border)
            .rounded_lg()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(div().w(px(80.)).pt_1().child(label("Convert to", theme)))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(format_picker)
                            .children(self.format.note().map(|note| {
                                div().text_xs().text_color(theme.muted).child(note)
                            }))
                            .children(quality),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(80.)).child(label("Save to", theme)))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(output_label))
                    .children(self.output_dir.is_some().then(|| {
                        button("output-reset", "Reset", theme, false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.output_dir = None;
                                cx.notify();
                            },
                        ))
                    }))
                    .child(
                        button("output-pick", "Choose folder…", theme, false)
                            .on_click(cx.listener(Self::pick_output_dir)),
                    ),
            )
    }

    fn render_footer(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self
            .items
            .iter()
            .filter(|item| self.needs_conversion(item))
            .count();
        let converting = self
            .items
            .iter()
            .filter(|item| matches!(item.status, Status::Converting))
            .count();
        let failed = self
            .items
            .iter()
            .filter(|item| matches!(item.status, Status::Failed(_)))
            .count();

        let summary: SharedString = if let Some(notice) = &self.notice {
            notice.clone()
        } else if converting > 0 {
            format!("Converting {converting} image(s)…").into()
        } else if failed > 0 {
            format!("{failed} image(s) could not be converted.").into()
        } else if self.items.is_empty() {
            "".into()
        } else {
            format!("{} image(s) in the list", self.items.len()).into()
        };

        let convert_label = match pending {
            0 => "Convert".to_string(),
            1 => format!("Convert 1 image to {}", self.format.label()),
            n => format!("Convert {n} images to {}", self.format.label()),
        };

        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().text_sm().text_color(theme.muted).child(summary))
            .children((!self.items.is_empty()).then(|| {
                button("add-more", "Add images…", theme, false)
                    .on_click(cx.listener(Self::pick_files))
            }))
            .children((!self.items.is_empty()).then(|| {
                button("clear", "Clear list", theme, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.items.clear();
                        this.notice = None;
                        cx.notify();
                    },
                ))
            }))
            .child(
                button("convert", convert_label, theme, true)
                    .when(pending == 0, |this| this.opacity(0.5))
                    .when(pending > 0, |this| {
                        this.on_click(cx.listener(Self::convert_all))
                    }),
            )
    }
}

impl Render for ConverterView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
            .bg(theme.bg)
            .text_color(theme.text)
            .text_base()
            .child(self.render_header(theme))
            .child(self.render_list(theme, cx))
            .child(self.render_settings(theme, cx))
            .child(self.render_footer(theme, cx))
    }
}

fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    theme: Theme,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    let (bg, fg, hover) = if primary {
        (theme.accent, theme.accent_text, theme.accent.opacity(0.85))
    } else {
        (theme.panel, theme.text, theme.hover)
    };
    div()
        .id(id.into())
        .flex_none()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(if primary { theme.accent } else { theme.border })
        .bg(bg)
        .text_color(fg)
        .text_sm()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(text.into())
}

fn label(text: &'static str, theme: Theme) -> impl IntoElement {
    div().text_sm().text_color(theme.muted).child(text)
}

fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let bytes = bytes as f64;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < KB * KB {
        format!("{:.1} KB", bytes / KB)
    } else {
        format!("{:.1} MB", bytes / (KB * KB))
    }
}
