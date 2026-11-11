-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeNestedKindLikeA.dhall | FileCheck %s

-- CHECK: {{Sort}}
