-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordTypeMergeTwoA.dhall | FileCheck %s

-- CHECK: {{Type}}
