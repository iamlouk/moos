-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeTwoKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Kind, y : Kind [}]}}
