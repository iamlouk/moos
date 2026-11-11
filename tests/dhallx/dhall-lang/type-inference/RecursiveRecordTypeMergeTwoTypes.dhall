-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeTwoTypesA.dhall | FileCheck %s

-- CHECK: {{Kind}}
