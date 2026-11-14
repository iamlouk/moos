-- RUN: %dhall --parse %lang/tests/parser/success/text/dollarSignA.dhall | FileCheck %s

-- CHECK: {{"\$"}}
