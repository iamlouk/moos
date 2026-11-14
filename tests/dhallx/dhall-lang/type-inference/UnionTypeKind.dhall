-- RUN: %dhall --check %lang/tests/type-inference/success/unit/UnionTypeKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
