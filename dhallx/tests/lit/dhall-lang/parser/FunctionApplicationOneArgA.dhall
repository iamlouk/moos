-- RUN: %dhall --parse %lang/tests/parser/success/unit/FunctionApplicationOneArgA.dhall | FileCheck %s

-- CHECK: {{f x}}
