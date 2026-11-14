-- RUN: %dhall --parse %lang/tests/parser/success/text/dollarSignA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"\$"}}
