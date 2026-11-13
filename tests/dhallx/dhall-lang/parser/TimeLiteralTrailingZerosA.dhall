-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeLiteralTrailingZerosA.dhall | FileCheck %s

-- CHECK: {{12:00:00\.100}}
