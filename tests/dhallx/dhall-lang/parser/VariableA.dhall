-- RUN: %dhall --parse %lang/tests/parser/success/unit/VariableA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{x}}
