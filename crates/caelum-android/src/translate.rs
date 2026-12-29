// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Translates a message on the device, through
//! `im.caelum.app.Translate` (ML Kit): its language is identified and
//! the text translated there, so nothing is sent anywhere to be read.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use ::jni::objects::{JClass, JString, JValue};
use caelum_ui::Translator;

/// Who waits for each translation, by the number it was given.
struct Waiting {
    last: i64,
    each: HashMap<i64, async_channel::Sender<Result<(String, String), String>>>,
}

static WAITING: LazyLock<Mutex<Waiting>> = LazyLock::new(|| {
    Mutex::new(Waiting {
        last: 0,
        each: HashMap::new(),
    })
});

const UNAVAILABLE: &str =
    "On-device translation is not available on this device. It needs Google Play services.";

/// Translates text into the language named by its tag, on the device.
pub fn translator() -> Translator {
    Arc::new(|text: String, target: String| {
        let (sender, done) = async_channel::bounded(1);
        let id = {
            let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
            waiting.last += 1;
            let id = waiting.last;
            waiting.each.insert(id, sender);
            id
        };
        let asked = crate::audio::with_class("im.caelum.app.Translate", |env, class| {
            let text = env.new_string(&text)?;
            let target = env.new_string(&target)?;
            env.call_static_method(
                class,
                ::jni::jni_str!("translate"),
                ::jni::jni_sig!("(JLjava/lang/String;Ljava/lang/String;)V"),
                &[
                    JValue::Long(id),
                    JValue::Object(&text),
                    JValue::Object(&target),
                ],
            )?;
            Ok(())
        });
        if let Err(e) = asked {
            log::warn!("asking for a translation: {e}");
            answer(id, Err(UNAVAILABLE.to_owned()));
        }
        done
    })
}

fn answer(id: i64, done: Result<(String, String), String>) {
    let sender = WAITING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .each
        .remove(&id);
    if let Some(sender) = sender {
        let _ = sender.try_send(done);
    }
}

/// Called by `im.caelum.app.Translate` with the translation of the
/// message `id` asked about, or with a problem for the user.
#[unsafe(no_mangle)]
extern "system" fn Java_im_caelum_app_Translate_translated<'local>(
    mut env: ::jni::EnvUnowned<'local>,
    _class: JClass<'local>,
    id: ::jni::sys::jlong,
    text: JString<'local>,
    source: JString<'local>,
    problem: JString<'local>,
) {
    let read = |env: &mut ::jni::EnvUnowned<'local>, value: &JString<'local>| {
        env.with_env(|env| -> ::jni::errors::Result<_> {
            if value.is_null() {
                return Ok(None);
            }
            value.try_to_string(env).map(Some)
        })
        .resolve::<::jni::errors::LogErrorAndDefault>()
    };
    let problem = read(&mut env, &problem);
    let text = read(&mut env, &text);
    let source = read(&mut env, &source).unwrap_or_default();
    answer(
        id,
        match (problem, text) {
            (Some(problem), _) => Err(problem),
            (None, Some(text)) => Ok((text, source)),
            (None, None) => Err("This message could not be translated.".to_owned()),
        },
    );
}
