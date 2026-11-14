-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeTwoTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Type, y : Type [}]}}
