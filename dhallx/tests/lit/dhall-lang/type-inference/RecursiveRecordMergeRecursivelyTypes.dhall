-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRecursivelyTypesA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{] a : Type, b : Type [}] [}]}}
