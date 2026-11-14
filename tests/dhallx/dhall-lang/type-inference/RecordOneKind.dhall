-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordOneKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Kind [}]}}
