-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionTypeKindKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
