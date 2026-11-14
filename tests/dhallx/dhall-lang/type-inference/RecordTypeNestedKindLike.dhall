-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeNestedKindLikeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
