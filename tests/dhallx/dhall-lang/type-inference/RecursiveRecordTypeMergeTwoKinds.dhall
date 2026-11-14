-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeTwoKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
