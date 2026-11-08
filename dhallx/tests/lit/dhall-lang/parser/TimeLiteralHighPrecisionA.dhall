-- RUN: %dhall --parse %lang/tests/parser/success/unit/TimeLiteralHighPrecisionA.dhall | FileCheck %s

-- CHECK: {{\(9 : \(0 : 0\.09876543210987654\)\)}}
