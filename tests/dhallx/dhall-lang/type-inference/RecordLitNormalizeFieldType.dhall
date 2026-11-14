-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordLitNormalizeFieldTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Bool [}]}}
