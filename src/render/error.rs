use thiserror::Error;
use wgpu::{CreateSurfaceError, RequestAdapterError, RequestDeviceError};

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("The swap chain has been lost and needs to be recreated")]
    Lost,
    #[error("There is no more memory left to allocate a new frame")]
    OutOfMemory,
    #[error("The surface is outdated and needs to be reconfigured")]
    Outdated,
    #[error("The surface has no texture for this frame")]
    Unavailable,
    #[error("Acquiring the surface texture raised a validation error")]
    Validation,
    #[error("Cannot create surface: {0}")]
    CreateSurface(#[from] CreateSurfaceError),
    #[error("Cannot request adapter: {0}")]
    RequestAdapter(#[from] RequestAdapterError),
    #[error("Cannot request device: {0}")]
    RequestDevice(#[from] RequestDeviceError),
    #[error("Window handle error: {0}")]
    HandleError(String),
    #[error("Buffer overflow: {0}")]
    BufferOverflow(usize),
    
}