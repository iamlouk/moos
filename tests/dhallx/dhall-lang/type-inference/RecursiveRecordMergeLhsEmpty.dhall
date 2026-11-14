-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeLhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Bool [}]}}
