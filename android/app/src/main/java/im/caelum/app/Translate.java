// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.
package im.caelum.app;

import com.google.mlkit.common.model.DownloadConditions;
import com.google.mlkit.nl.languageid.LanguageIdentification;
import com.google.mlkit.nl.languageid.LanguageIdentifier;
import com.google.mlkit.nl.translate.TranslateLanguage;
import com.google.mlkit.nl.translate.Translation;
import com.google.mlkit.nl.translate.Translator;
import com.google.mlkit.nl.translate.TranslatorOptions;

/**
 * Translates a message on the device with ML Kit, when the user asks from
 * its menu. The language is identified first, then the model for the pair
 * is downloaded if it is not here yet (the one network use; translating
 * itself never leaves the device), then the text is translated. Each
 * {@link #translate} is answered by one {@link #translated}, with the
 * translation or with a problem for the user: a language ML Kit does not
 * know, one it cannot tell, or no Google Play services to run it.
 */
public final class Translate {
    private Translate() {}

    /** Called from Rust on any thread. {@code target} is a language tag. */
    public static void translate(long id, String text, String target) {
        String wanted = TranslateLanguage.fromLanguageTag(target);
        if (wanted == null) {
            translated(id, null, null, "On-device translation does not know that language yet.");
            return;
        }
        LanguageIdentifier identifier;
        try {
            identifier = LanguageIdentification.getClient();
        } catch (Throwable e) {
            translated(id, null, null, unavailable());
            return;
        }
        identifier.identifyLanguage(text)
                .addOnSuccessListener(source -> {
                    identifier.close();
                    if (source == null || source.equals("und")) {
                        translated(id, null, null,
                                "The language of this message could not be told.");
                    } else if (source.equals(wanted)) {
                        translated(id, text, name(source), null);
                    } else if (TranslateLanguage.fromLanguageTag(source) == null) {
                        translated(id, null, null,
                                "On-device translation does not know this message's "
                                        + "language yet.");
                    } else {
                        translate(id, text, source, wanted);
                    }
                })
                .addOnFailureListener(e -> {
                    identifier.close();
                    translated(id, null, null, unavailable());
                });
    }

    private static void translate(long id, String text, String source, String target) {
        Translator translator;
        try {
            translator = Translation.getClient(new TranslatorOptions.Builder()
                    .setSourceLanguage(source)
                    .setTargetLanguage(target)
                    .build());
        } catch (Throwable e) {
            translated(id, null, null, unavailable());
            return;
        }
        translator.downloadModelIfNeeded(new DownloadConditions.Builder().build())
                .addOnSuccessListener(unused -> translator.translate(text)
                        .addOnSuccessListener(done -> {
                            translator.close();
                            translated(id, done, name(source), null);
                        })
                        .addOnFailureListener(e -> {
                            translator.close();
                            translated(id, null, null,
                                    "This message could not be translated.");
                        }))
                .addOnFailureListener(e -> {
                    translator.close();
                    translated(id, null, null,
                            "The translation model could not be downloaded. "
                                    + "Check the connection and try again.");
                });
    }

    /** A language's name in English, for "(translated from Croatian)". */
    private static String name(String tag) {
        String name = java.util.Locale.forLanguageTag(tag)
                .getDisplayLanguage(java.util.Locale.ENGLISH);
        return name == null || name.isEmpty() ? tag : name;
    }

    private static String unavailable() {
        return "On-device translation is not available on this device. "
                + "It needs Google Play services.";
    }

    /**
     * The translation of the message {@code id} asked about, or, with a
     * problem, what to tell the user instead.
     */
    private static native void translated(long id, String text, String source, String problem);
}
