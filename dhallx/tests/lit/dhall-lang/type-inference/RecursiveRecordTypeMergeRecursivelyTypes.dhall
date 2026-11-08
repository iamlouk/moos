-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeRecursivelyTypesA.dhall | FileCheck %s

-- CHECK: {{Kind}}
