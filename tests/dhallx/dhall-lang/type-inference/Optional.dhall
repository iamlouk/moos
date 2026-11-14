-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OptionalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type -> Type}}
