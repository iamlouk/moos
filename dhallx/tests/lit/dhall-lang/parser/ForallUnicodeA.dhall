-- RUN: %dhall --parse %lang/tests/parser/success/unit/ForallUnicodeA.dhall | FileCheck %s

-- CHECK: {{forall x : T -> y}}
