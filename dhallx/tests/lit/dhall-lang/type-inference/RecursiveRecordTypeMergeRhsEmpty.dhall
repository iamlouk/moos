-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{Type}}
