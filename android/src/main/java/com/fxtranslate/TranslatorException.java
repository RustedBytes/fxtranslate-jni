package com.fxtranslate;

/** Thrown when a model cannot be loaded or the native engine fails. */
public class TranslatorException extends RuntimeException {
    private static final long serialVersionUID = 1L;

    public TranslatorException(String message) {
        super(message);
    }
}
