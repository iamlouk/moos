-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeTwoKindsA.dhall | FileCheck %s

-- CHECK: {{Sort}}
