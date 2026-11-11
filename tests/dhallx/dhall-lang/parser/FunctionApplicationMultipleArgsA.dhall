-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionApplicationMultipleArgsA.dhall | FileCheck %s

-- CHECK: {{f x y z}}
