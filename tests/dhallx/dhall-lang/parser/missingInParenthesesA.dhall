-- RUN: %dhall --parse %lang/tests/parser/success/missingInParenthesesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{missing}}
