-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordTypeKindLikeA.dhall | FileCheck %s

-- CHECK: {{Sort}}
