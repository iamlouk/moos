-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Kind [}]}}
