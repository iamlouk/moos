-- RUN: not %dhall --parse %lang/tests/parser/failure/unit/ProjectionTwoCommas.dhall 2>&1 | FileCheck %s

-- CHECK: {{error}}
