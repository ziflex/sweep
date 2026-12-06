package main

import (
	"github.com/ziflex/sweep/internal/platform"
	"github.com/ziflex/sweep/internal/platform/darwin"
)

func newProvider() platform.Provider { return darwin.New() }
