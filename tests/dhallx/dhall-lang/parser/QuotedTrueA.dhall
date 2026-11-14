-- RUN: %dhall --parse %lang/tests/parser/success/unit/QuotedTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{True}}
