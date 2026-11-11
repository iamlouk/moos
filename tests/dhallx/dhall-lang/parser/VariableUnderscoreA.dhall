-- RUN: %dhall --parse %lang/tests/parser/success/unit/VariableUnderscoreA.dhall | FileCheck %s

-- CHECK: {{_}}
