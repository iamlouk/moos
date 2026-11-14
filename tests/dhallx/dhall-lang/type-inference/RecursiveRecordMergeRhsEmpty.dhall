-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Bool [}]}}
