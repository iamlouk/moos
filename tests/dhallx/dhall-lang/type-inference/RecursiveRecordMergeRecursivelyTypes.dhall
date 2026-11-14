-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRecursivelyTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{] a : Type, b : Type [}] [}]}}
