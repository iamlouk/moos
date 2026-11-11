-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitTrailingCommaA.dhall | FileCheck %s

-- CHECK: {{\[x, y\]}}
