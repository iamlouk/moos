-- RUN: %dhall < %s | FileCheck %s
-- CHECK: 30
let x = ./data/simple.dhall in x * 10
