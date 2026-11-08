-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeDeepA.dhall | FileCheck %s

-- CHECK: {{Type}}
