-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitNormalizeFieldTypeA.dhall | FileCheck %s

-- CHECK: {{[{] x : Bool [}]}}
