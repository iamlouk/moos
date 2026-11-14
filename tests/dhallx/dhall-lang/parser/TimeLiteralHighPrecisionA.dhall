-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeLiteralHighPrecisionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{09:00:00\.0987654321098765432109876543210000000000}}
