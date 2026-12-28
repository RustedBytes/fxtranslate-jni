#!/usr/bin/env python3
"""Check that every Java `native` method has a Rust export with matching types.

Also checks the receiver: a static native gets the class (JClass), an instance
native the object (JObject); mixing them up is just as silent as a type error.

JNI binds native methods by name only: a Rust export whose parameter or return
types differ from the Java declaration links fine and then corrupts memory at
the first call. This compares both sides type by type. Run from the repo root.
"""
import re
import sys
from pathlib import Path

JAVA_DIR = Path("android/src/main/java/com/fxtranslate")
RUST = Path("src/exports.rs")

# Java type -> Rust parameter type, and Java type -> Rust return type.
PARAM = {"String": "JString", "String[]": "JObjectArray", "byte[]": "JByteArray",
         "long": "jlong", "int": "jint", "boolean": "jboolean"}
RET = {"String": "jstring", "String[]": "jobjectArray", "long": "jlong",
       "int": "jint", "boolean": "jboolean", "void": None}


def java_natives():
    out = {}
    for f in sorted(JAVA_DIR.glob("*.java")):
        src = f.read_text()
        pattern = r"\b(static\s+)?native\s+([\w\[\]]+)\s+(\w+)\s*\(([^)]*)\)"
        for m in re.finditer(pattern, src):
            static, ret, name, params = m.groups()
            types = [p.split()[0] for p in params.split(",") if p.strip()]
            # A static native receives the class, an instance native the object.
            receiver = "JClass" if static else "JObject"
            out[f"Java_com_fxtranslate_{f.stem}_{name}"] = (ret, [receiver] + types)
    return out


def rust_exports():
    out = {}
    src = RUST.read_text()
    pattern = r'extern\s+"system"\s+fn\s+(Java_\w+)\s*\(([^)]*)\)\s*(?:->\s*([\w:]+))?'
    for m in re.finditer(pattern, src):
        name, params, ret = m.groups()
        types = [p.split(":", 1)[1].strip() for p in params.split(",") if ":" in p]
        if types[:1] != ["JNIEnv"]:
            sys.exit(f"{name}: first parameter must be JNIEnv")
        out[name] = (ret, types[1:])
    return out


def main():
    java, rust = java_natives(), rust_exports()
    errors = []
    for name in sorted(java.keys() | rust.keys()):
        if name not in rust:
            errors.append(f"{name}: declared in Java, not exported by Rust")
            continue
        if name not in java:
            errors.append(f"{name}: exported by Rust, no Java declaration")
            continue
        (jret, jparams), (rret, rparams) = java[name], rust[name]
        if RET.get(jret, "?") != rret:
            errors.append(f"{name}: returns {jret} in Java but {rret or '()'} in Rust")
        want = jparams[:1] + [PARAM.get(t, f"<unmapped {t}>") for t in jparams[1:]]
        if want != rparams:
            errors.append(f"{name}: Java ({', '.join(jparams[1:])}) needs Rust ({', '.join(want)}), "
                          f"got ({', '.join(rparams)})")
    for e in errors:
        print("error:", e)
    if errors:
        sys.exit(1)
    print(f"ok: {len(java)} native methods match")


if __name__ == "__main__":
    main()
