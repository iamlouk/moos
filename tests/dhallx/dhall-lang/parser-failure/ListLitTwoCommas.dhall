-- RUN: not %dhall --parse %lang/tests/parser/failure/unit/ListLitTwoCommas.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
