-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRecursivelyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{] a : Bool, b : Bool [}] [}]}}
