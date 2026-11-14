-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeKindLikeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
