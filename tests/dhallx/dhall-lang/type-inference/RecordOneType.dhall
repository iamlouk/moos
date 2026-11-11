-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordOneTypeA.dhall | FileCheck %s

-- CHECK: {{[{] x : Type [}]}}
