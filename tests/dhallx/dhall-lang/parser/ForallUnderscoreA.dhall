-- RUN: %dhall --parse %lang/tests/parser/success/unit/ForallUnderscoreA.dhall | FileCheck %s

-- CHECK: {{forall _ : T -> x}}
