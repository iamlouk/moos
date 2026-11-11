-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeKindA.dhall | FileCheck %s

-- CHECK: {{Sort}}
