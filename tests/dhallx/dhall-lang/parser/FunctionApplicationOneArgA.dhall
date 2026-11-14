-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionApplicationOneArgA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{f x}}
