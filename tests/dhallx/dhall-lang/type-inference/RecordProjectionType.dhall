-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionTypeA.dhall | FileCheck %s

-- CHECK: {{[{] x : Type [}]}}
