-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Type [}]}}
