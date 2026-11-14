-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
