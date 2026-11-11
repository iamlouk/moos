-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRecursivelyKindsA.dhall | FileCheck %s

-- CHECK: {{Sort}}
