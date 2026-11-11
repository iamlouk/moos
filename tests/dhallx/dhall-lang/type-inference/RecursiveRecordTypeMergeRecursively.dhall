-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRecursivelyA.dhall | FileCheck %s

-- CHECK: {{Type}}
