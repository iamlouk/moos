-- RUN: %dhall --parse %lang/tests/parser/success/unit/ForallA.dhall | FileCheck %s

-- CHECK: {{forall x : T -> x}}
