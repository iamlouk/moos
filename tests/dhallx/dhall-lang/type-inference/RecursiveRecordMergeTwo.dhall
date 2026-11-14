-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeTwoA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Bool, y : Bool [}]}}
