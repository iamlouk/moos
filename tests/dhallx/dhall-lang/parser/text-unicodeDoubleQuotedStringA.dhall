-- RUN: %dhall --parse %lang/tests/parser/success/text/unicodeDoubleQuotedStringA.dhall | FileCheck %s

-- CHECK: {{"∀\(a : Type\) → a"}}
