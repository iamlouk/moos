-- RUN: %dhall --parse %lang/tests/parser/success/text/unicodeDoubleQuotedStringA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"∀\(a : Type\) → a"}}
