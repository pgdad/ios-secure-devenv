# Guest image for the FINAL product (Bedrock only). Built with Packer and the Tart plugin:
#
#   zsh images/stage.sh <policy name> <policy folder> <trusted keys> [<CA bundle>]
#   packer init images
#   PKR_VAR_dev_password=... PKR_VAR_admin_new_password=... \
#     packer build -var policy=<policy name> -var base_image=<image> images
#
# The base image must already hold macOS and Xcode (a pinned image from the company's
# registry). Nothing from guest/dev is ever staged, so a subscription cannot get in.

packer {
  required_plugins {
    tart = {
      version = ">= 1.12.0"
      source  = "github.com/cirruslabs/tart"
    }
  }
}

variable "base_image" {
  type        = string
  description = "Pinned Tart image with macOS and Xcode, from the company's registry."
}

variable "vm_name" {
  type    = string
  default = "ios-dev-final"
}

variable "policy" {
  type        = string
  description = "Name of the signed policy to install (a file <name>.yaml in the staged policy folder)."
}

variable "xcode_path" {
  type        = string
  default     = ""
  description = "Where Xcode is in the base image. Empty: the Xcode the base image has selected."
}

variable "remove_casks" {
  type        = string
  default     = "claude-code codex kiro-cli"
  description = "Homebrew casks of the base image to remove: agent tools that would run outside the sandbox."
}

variable "admin_user" {
  type    = string
  default = "admin"
}

variable "admin_password" {
  type        = string
  default     = "admin"
  sensitive   = true
  description = "Password of the admin user in the base image. The build replaces it."
}

variable "admin_new_password" {
  type        = string
  sensitive   = true
  description = "Password the admin user gets in the last build step, at least 12 characters. Keep it with the image's owner."
}

variable "dev_password" {
  type        = string
  sensitive   = true
  description = "First password of the non-admin user dev. The developer changes it at first sign-in."
}

variable "stage_dir" {
  type        = string
  default     = "images/build/stage"
  description = "Folder made by images/stage.sh."
}

source "tart-cli" "guest" {
  vm_base_name = var.base_image
  vm_name      = var.vm_name
  cpu_count    = 6
  memory_gb    = 16
  disk_size_gb = 150
  headless     = true
  ssh_username = var.admin_user
  ssh_password = var.admin_password
  ssh_timeout  = "300s"
}

build {
  sources = ["source.tart-cli.guest"]

  provisioner "shell" {
    inline = ["mkdir -p -m 700 /Users/${var.admin_user}/devfence-stage"]
  }

  provisioner "file" {
    source      = "${var.stage_dir}/"
    destination = "/Users/${var.admin_user}/devfence-stage"
  }

  # dev user, Xcode first launch, nono, herdr, Claude Code
  provisioner "shell" {
    environment_vars = [
      "DEV_PASSWORD=${var.dev_password}",
      "XCODE=${var.xcode_path}",
      "REMOVE_CASKS=${var.remove_casks}",
    ]
    inline = ["zsh /Users/${var.admin_user}/devfence-stage/base.sh"]
  }

  # devfence, the signed policy and everything rendered from it; stops on a bad signature
  provisioner "shell" {
    inline = ["zsh /Users/${var.admin_user}/devfence-stage/install.sh ${var.policy} --image-build"]
  }

  # last: new admin password, no automatic sign-in, staging folder removed
  provisioner "shell" {
    environment_vars = [
      "ADMIN_OLD_PASSWORD=${var.admin_password}",
      "ADMIN_NEW_PASSWORD=${var.admin_new_password}",
    ]
    inline = ["zsh /Users/${var.admin_user}/devfence-stage/finish.sh"]
  }
}
