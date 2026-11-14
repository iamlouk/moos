-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionApplicationMultipleArgsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{f x y z}}
