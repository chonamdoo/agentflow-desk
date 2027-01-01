"""Errors raised by plugkit."""


class PluginError(Exception):
    """Base of every plugkit error."""


class PluginNotFound(PluginError, KeyError):
    """No plugin is registered under the requested name."""


class PluginConflict(PluginError, ValueError):
    """The name (or an alias) is already registered."""
