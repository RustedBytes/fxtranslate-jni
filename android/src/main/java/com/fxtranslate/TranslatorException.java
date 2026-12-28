package com.fxtranslate;

/** Thrown when a model cannot be loaded or the native engine fails. */
public class TranslatorException extends RuntimeException {
    public TranslatorException(String message) {
        super(message);
    }
}
