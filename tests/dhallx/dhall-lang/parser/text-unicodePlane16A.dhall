-- RUN: %dhall --parse %lang/tests/parser/success/text/unicodePlane16A.dhall | FileCheck %s

-- CHECK: {{"􏿽🿽"}}
