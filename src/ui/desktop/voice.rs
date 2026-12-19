use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use gtk4::gio;
use std::cell::RefCell;
use std::ffi::OsStr;

const SAMPLE_RATE: u32 = 16_000;
const LIMIT_SECONDS: u32 = 120;
const PCM_LIMIT: usize = (2 * SAMPLE_RATE * LIMIT_SECONDS) as usize;
const PLAYBACK_LIMIT: usize = 12 * 1024 * 1024;

struct Capture {
    child: gio::Subprocess,
    stopped: Cell<bool>,
}

impl Capture {
    fn start() -> Result<Self> {
        let args = [
            "pw-record",
            "--raw",
            "--rate",
            "16000",
            "--channels",
            "1",
            "--format",
            "s16",
            "--media-role",
            "Communication",
            "-",
        ];
        let args = args.map(OsStr::new);
        let child = gio::Subprocess::newv(
            &args,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            child,
            stopped: Cell::new(false),
        })
    }

    fn stop(&self) {
        if !self.stopped.replace(true) {
            self.child.force_exit();
        }
    }

    async fn read(&self) -> Result<Vec<u8>> {
        let input = self
            .child
            .stdout_pipe()
            .ok_or("Missing PipeWire recording stream")?;
        let mut bytes = Vec::new();
        loop {
            let remaining = PCM_LIMIT.saturating_sub(bytes.len());
            if remaining == 0 {
                self.stop();
                break;
            }
            let part = input
                .read_bytes_future(remaining.min(16 * 1024), glib::Priority::DEFAULT)
                .await
                .map_err(|e| e.to_string())?;
            if part.is_empty() {
                break;
            }
            bytes.extend_from_slice(&part);
        }
        self.child.wait_future().await.map_err(|e| e.to_string())?;
        if !self.stopped.get() && !self.child.is_successful() {
            return Err("PipeWire could not record from the microphone".into());
        }
        bytes.truncate(bytes.len() / 2 * 2);
        Ok(bytes)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct EnableOnDrop(glib::WeakRef<gtk4::Button>);
impl Drop for EnableOnDrop {
    fn drop(&mut self) {
        if let Some(button) = self.0.upgrade() {
            button.set_sensitive(true);
        }
    }
}

fn wav(pcm: &[u8]) -> Result<Vec<u8>> {
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > PCM_LIMIT {
        return Err("Invalid recording size".into());
    }
    let size = pcm.len() as u32;
    let mut buffer = Vec::with_capacity(44 + pcm.len());
    buffer.extend_from_slice(b"RIFF");
    buffer.extend_from_slice(&(36 + size).to_le_bytes());
    buffer.extend_from_slice(b"WAVEfmt ");
    buffer.extend_from_slice(&16_u32.to_le_bytes()); // PCM fmt chunk
    buffer.extend_from_slice(&1_u16.to_le_bytes()); // PCM format
    buffer.extend_from_slice(&1_u16.to_le_bytes()); // mono
    buffer.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    buffer.extend_from_slice(&(2 * SAMPLE_RATE).to_le_bytes());
    buffer.extend_from_slice(&2_u16.to_le_bytes());
    buffer.extend_from_slice(&16_u16.to_le_bytes());
    buffer.extend_from_slice(b"data");
    buffer.extend_from_slice(&size.to_le_bytes());
    buffer.extend_from_slice(pcm);
    Ok(buffer)
}

fn audio_bytes(data_url: &str) -> Result<Vec<u8>> {
    let (meta, data) = data_url.split_once(',').ok_or("Invalid audio response")?;
    let mime = meta
        .strip_prefix("data:")
        .and_then(|v| v.strip_suffix(";base64"))
        .ok_or("Invalid audio response")?;
    if !matches!(
        mime,
        "audio/mpeg"
            | "audio/mp3"
            | "audio/wav"
            | "audio/x-wav"
            | "audio/ogg"
            | "audio/opus"
            | "audio/flac"
            | "audio/webm"
            | "audio/mp4"
            | "audio/aac"
    ) || data.len() > PLAYBACK_LIMIT.div_ceil(3) * 4
    {
        return Err("Unsupported or oversized audio response".into());
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| "Invalid audio response")?;
    if bytes.is_empty() || bytes.len() > PLAYBACK_LIMIT {
        return Err("Unsupported or oversized audio response".into());
    }
    Ok(bytes)
}

pub(super) fn show(p: &Page) {
    let l = p.l;
    p.append(&heading(l.t("Голосовой ввод", "Dictation", "Diktat")));
    p.append(&caption(l.t(
        "Микрофон включается только по кнопке. До нажатия «Расшифровать» запись остаётся на этом компьютере.",
        "The mic starts only when you press Record. Audio stays on this computer until you choose Transcribe.",
        "Das Mikrofon startet erst mit Aufnahme. Bis Transkribieren bleibt die Aufnahme auf diesem Computer.",
    )));
    let capture: Rc<RefCell<Option<Rc<Capture>>>> = Rc::new(RefCell::new(None));
    let pcm: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
    let record = button(l.t("Запись", "Record", "Aufnehmen"));
    let stop = button(l.t("Остановить запись", "Stop recording", "Aufnahme stoppen"));
    let send = button(l.t("Расшифровать", "Transcribe", "Transkribieren"));
    let status = caption("");
    stop.set_sensitive(false);
    send.set_sensitive(false);
    let controls = line(6);
    controls.append(&record);
    controls.append(&stop);
    controls.append(&send);
    p.append(&controls);
    p.append(&status);
    if let Some(overlay) = p.overlay.upgrade() {
        let capture = capture.clone();
        let data = pcm.clone();
        overlay.connect_unmap(move |_| {
            if let Some(current) = capture.borrow_mut().take() {
                current.stop();
            }
            data.borrow_mut().clear();
        });
    }
    let c = capture.clone();
    stop.connect_clicked(move |b| {
        if let Some(recording) = c.borrow().as_ref() {
            recording.stop();
        }
        b.set_sensitive(false);
    });
    let r = capture.clone();
    let data = pcm.clone();
    let page = p.clone();
    let (stop_ref, send_ref, status_ref) = (stop.downgrade(), send.downgrade(), status.downgrade());
    record.connect_clicked(move |b| {
        if !b.is_sensitive() {
            return;
        }
        let (Some(stop), Some(send), Some(status)) =
            (stop_ref.upgrade(), send_ref.upgrade(), status_ref.upgrade())
        else {
            return;
        };
        #[cfg(test)]
        if let Some(bytes) = FIXTURE.with(|slot| slot.take()) {
            data.replace(bytes);
            send.set_sensitive(true);
            return;
        }
        let current = match Capture::start() {
            Ok(c) => Rc::new(c),
            Err(e) => {
                page.error(&format!(
                    "{} · {e}",
                    l.t(
                        "Не удалось запустить запись PipeWire (pw-record)",
                        "Could not start PipeWire recording (pw-record)",
                        "PipeWire-Aufnahme konnte nicht gestartet werden (pw-record)",
                    )
                ));
                return;
            }
        };
        r.replace(Some(current.clone()));
        data.borrow_mut().clear();
        status.set_label(l.t("Идёт запись…", "Recording…", "Aufnahme läuft…"));
        b.set_sensitive(false);
        stop.set_sensitive(true);
        send.set_sensitive(false);
        let expired = Rc::downgrade(&current);
        glib::timeout_add_seconds_local_once(LIMIT_SECONDS, move || {
            if let Some(capture) = expired.upgrade() {
                capture.stop();
            }
        });
        let (record, stop, send, status) = (
            b.downgrade(),
            stop.downgrade(),
            send.downgrade(),
            status.downgrade(),
        );
        let (r, data, page) = (r.clone(), data.clone(), page.clone());
        glib::spawn_future_local(async move {
            let result = current.read().await;
            current.stop();
            if !r
                .borrow()
                .as_ref()
                .is_some_and(|active| Rc::ptr_eq(active, &current))
            {
                return;
            }
            r.take();
            if let Some(b) = record.upgrade() {
                b.set_sensitive(true);
            }
            if let Some(b) = stop.upgrade() {
                b.set_sensitive(false);
            }
            let Some(status) = status.upgrade() else {
                return;
            };
            match result {
                Ok(bytes) if !bytes.is_empty() => {
                    let seconds = bytes.len() as f64 / (2 * SAMPLE_RATE) as f64;
                    data.replace(bytes);
                    status.set_label(&format!(
                        "{} · {seconds:.1} s",
                        l.t("Запись готова", "Recording ready", "Aufnahme bereit")
                    ));
                    if let Some(b) = send.upgrade() {
                        b.set_sensitive(true);
                    }
                }
                Ok(_) => {
                    status.set_label(l.t("Запись пуста", "Recording is empty", "Aufnahme ist leer"))
                }
                Err(e) => {
                    status.set_label("");
                    page.error(&e);
                }
            }
        });
    });

    let session = p.mw.active_id();
    let dialog = p.clone();
    let record = record.downgrade();
    let page = p.clone();
    send.connect_clicked(move |b| {
        if !b.is_sensitive() {
            return;
        }
        if let Some(record) = record.upgrade() {
            record.set_sensitive(false);
        }
        let unblock = EnableOnDrop(record.clone());
        let recorded = wav(&pcm.borrow());
        let original = session.clone();
        let dialog = dialog.clone();
        let p = page.clone();
        page.run(b, async move {
            let _unblock = unblock;
            if !p.mw.voice_scope_is_current(&p.api, original.as_deref()) {
                return Err(l
                    .t(
                        "Чат или профиль сменился. Откройте голосовой ввод заново.",
                        "The chat or profile changed. Reopen dictation.",
                        "Chat oder Profil haben sich geändert. Öffne das Diktat erneut.",
                    )
                    .into());
            }
            let recorded = recorded?;
            let reply = p
                .api
                .post(
                    "/api/audio/transcribe",
                    json!({
                        "data_url":format!("data:audio/wav;base64,{}", STANDARD.encode(recorded)),
                        "mime_type":"audio/wav"
                    }),
                )
                .await?;
            let transcript = reply["transcript"]
                .as_str()
                .filter(|_| reply["ok"] == true)
                .ok_or("Hermes did not return a transcript")?;
            if transcript.trim().is_empty() {
                p.toast(l.t(
                    "Речь не распознана",
                    "No speech detected",
                    "Keine Sprache erkannt",
                ));
                return Ok(());
            }
            if p.overlay.upgrade().is_some_and(|o| o.is_mapped()) {
                review_transcript(&dialog, original.clone(), transcript);
            }
            Ok(())
        });
    });
    playback(p);
}

fn review_transcript(parent: &Page, session: Option<String>, transcript: &str) {
    let p = parent.child(parent.l.t("Расшифровка", "Transcript", "Transkript"));
    let l = p.l;
    let mut form = Form::new(&p);
    form.multi(
        "text",
        l.t(
            "Проверьте текст перед вставкой",
            "Review text before inserting",
            "Text vor dem Einfügen prüfen",
        ),
        transcript,
    );
    let parent = parent.clone();
    form.submit(
        l.t(
            "Вставить в черновик",
            "Insert into draft",
            "In Entwurf einfügen",
        ),
        move |p, value, _| {
            let parent = parent.clone();
            let session = session.clone();
            async move {
                let text = txt(&value, "text").trim();
                if text.is_empty() {
                    return Ok(());
                }
                if !p.mw.insert_voice_draft(&p.api, session.as_deref(), text) {
                    return Err(l
                        .t(
                            "Чат или профиль сменился. Скопируйте текст вручную.",
                            "The chat or profile changed. Copy the text manually.",
                            "Chat oder Profil haben sich geändert. Kopiere den Text manuell.",
                        )
                        .into());
                }
                p.close();
                parent.close();
                Ok(())
            }
        },
    );
}

fn playback(p: &Page) {
    let l = p.l;
    p.append(&heading(l.t("Озвучивание", "Read aloud", "Vorlesen")));
    let last = {
        let st = p.mw.state().borrow();
        st.main_session_id
            .as_ref()
            .and_then(|id| st.live_sessions.get(id))
            .and_then(|session| {
                session.messages.iter().rev().find(|msg| {
                    msg.role == crate::state::MessageRole::Assistant
                        && !msg.is_streaming
                        && !msg.text.trim().is_empty()
                })
            })
            .map(|msg| msg.text.clone())
    };
    let Some(last) = last else {
        p.append(&caption(l.t(
            "В этом чате ещё нет готового ответа.",
            "This chat has no completed reply yet.",
            "Dieser Chat enthält noch keine fertige Antwort.",
        )));
        return;
    };
    let hint = caption(l.t(
        "Последний готовый ответ будет отправлен в голосовой движок профиля.",
        "The last completed reply will go to this profile’s text-to-speech provider.",
        "Die letzte fertige Antwort geht an die Sprachausgabe dieses Profils.",
    ));
    p.append(&hint);
    let synth = button(l.t(
        "Подготовить озвучивание",
        "Prepare audio",
        "Audio vorbereiten",
    ));
    let player = gtk4::MediaControls::new(gtk4::MediaStream::NONE);
    player.set_visible(false);
    let control = player.downgrade();
    p.action(&synth, move |p| {
        let last = last.clone();
        let control = control.clone();
        async move {
            if last.len() > 100 * 1024 {
                return Err("This reply is too long to synthesize at once".into());
            }
            let result = p.api.post("/api/audio/speak", json!({"text":last})).await?;
            let data = result["data_url"]
                .as_str()
                .filter(|_| result["ok"] == true)
                .ok_or("Hermes did not return audio")?;
            let bytes = audio_bytes(data)?;
            let Some(player) = control.upgrade() else {
                return Ok(());
            };
            let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
            let media = gtk4::MediaFile::for_input_stream(&stream);
            let page = p.clone();
            media.connect_error_notify(move |s| {
                if let Some(error) = s.error() {
                    page.error(&error.to_string());
                }
            });
            if let Some(old) = player.media_stream() {
                old.pause();
            }
            player.set_media_stream(Some(&media));
            player.set_visible(true);
            Ok(())
        }
    });
    if let Some(window) = p.overlay.upgrade() {
        let weak = player.downgrade();
        window.connect_unmap(move |_| {
            if let Some(player) = weak.upgrade() {
                if let Some(stream) = player.media_stream() {
                    stream.pause();
                }
                player.set_media_stream(gtk4::MediaStream::NONE);
            }
        });
    }
    p.append(&synth);
    p.append(&player);
}

#[cfg(test)]
thread_local! {
    static FIXTURE: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn fixture_recording() {
    FIXTURE.with(|fixture| assert!(fixture.replace(Some(vec![0; 320])).is_none()));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_pcm_is_encoded_as_mono_wav_and_only_audio_playback_is_accepted() {
        let wav = wav(&[0, 0, 0x34, 0x12]).unwrap();
        assert_eq!(&wav[..12], b"RIFF(\x00\x00\x00WAVE");
        assert_eq!(&wav[24..28], &16_000_u32.to_le_bytes());
        assert_eq!(&wav[36..], b"data\x04\x00\x00\x00\x00\x004\x12");
        let fixture = format!("data:audio/wav;base64,{}", STANDARD.encode(&wav));
        assert_eq!(audio_bytes(&fixture).unwrap(), wav);
        assert!(audio_bytes("data:text/html;base64,YQ==").is_err());
        assert!(audio_bytes("data:audio/mpeg;base64,").is_err());
    }
}
