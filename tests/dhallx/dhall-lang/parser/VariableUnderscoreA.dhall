-- RUN: %dhall --parse %lang/tests/parser/success/unit/VariableUnderscoreA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{_}}
