-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionTypeTypeKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Sort}}
