-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeRecursivelyKindsA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{] a : Kind, b : Kind [}] [}]}}
